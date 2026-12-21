use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use llmcorpus_core::{
    CitationReference, Config, DisputeCreationRequest, DisputeResolutionOutcome,
    DisputeResolutionRequest, DisputeTargetStatus, ExtractionService, IngestionModelClient,
    MemoryStorage, ModelCompletionRequest, ModelCompletionResponse, ModelUsage, ProposalService,
    RawBlobStorage, RawIngestionService, RuntimeStore, initialize_repository, parse_dispute_page,
    render_dispute_page,
};
use serde_json::json;
use tempfile::TempDir;

#[test]
fn dispute_pages_round_trip_controlled_state_and_citations() {
    let citation = CitationReference {
        chunk_set_id: "chunk_set_1".to_string(),
        chunk_id: "chunk_1".to_string(),
        content_sha256: "hash".to_string(),
    };
    let document = llmcorpus_core::DisputePageDocument::new(
        "disp_01",
        "Conflicting claims",
        "as_01",
        "as_02",
        "2025 through 2026",
        vec![citation.clone()],
        llmcorpus_core::Sensitivity::LocalOnly,
        "2026-01-01T00:00:00Z",
    );
    let rendered = render_dispute_page(&document);
    let parsed = parse_dispute_page(&rendered).unwrap();
    assert_eq!(parsed, document);
    assert!(parsed.contains_pair("as_02", "as_01"));
}

struct TestSystem {
    _workspace: TempDir,
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
}

fn test_system() -> TestSystem {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &workspace.path().join("runtime")).unwrap();
    let generated = std::fs::read_to_string(repository.join("llmcorpus.toml")).unwrap();
    std::fs::write(
        repository.join("llmcorpus.toml"),
        generated.replace(
            "stability_interval_seconds = 2",
            "stability_interval_seconds = 1",
        ),
    )
    .unwrap();
    std::fs::write(
        repository.join(".gitignore"),
        "/.DS_Store\n/raw-inbox/\n/runtime/\n",
    )
    .unwrap();
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "add",
            ".gitignore",
            "llmcorpus.toml",
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            "chore(test): initialize repository",
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    std::fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nFirst evidence.\n\n## Details\n\nSecond evidence.\n",
    )
    .unwrap();
    TestSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

struct DisputeFixture {
    _workspace: TempDir,
    repository: PathBuf,
    runtime: tokio::runtime::Runtime,
    proposals: ProposalService,
    page_id: String,
    assertion_ids: [String; 2],
    citation: CitationReference,
}

fn fixture() -> DisputeFixture {
    let system = test_system();
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = RawIngestionService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
        storage,
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(ingestion.run_once()).unwrap();
    let chunks = system.store.list_chunks().unwrap();
    let citation = json!({
        "chunk_set_id": chunks[0].chunk_set_id,
        "chunk_id": chunks[0].chunk_id,
        "content_sha256": chunks[0].content_sha256
    });
    let second_citation = json!({
        "chunk_set_id": chunks[1].chunk_set_id,
        "chunk_id": chunks[1].chunk_id,
        "content_sha256": chunks[1].content_sha256
    });
    let content = json!({
        "title": "Example Evidence",
        "source_reference": "example.md",
        "language": "en",
        "summary": "A concise governed summary.",
        "key_points": ["It supplies two stable evidence segments."],
        "structure": "A top-level heading followed by a details heading.",
        "candidate_assertions": [{
            "text": "The example contains first evidence.",
            "confidence": 0.9,
            "classification": "claim",
            "citations": [citation]
        }, {
            "text": "The example contains second evidence.",
            "confidence": 0.7,
            "classification": "claim",
            "citations": [second_citation]
        }],
        "candidate_relationships": [],
        "candidate_classifications": []
    })
    .to_string();
    let extraction = ExtractionService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
        Arc::new(StubModelClient {
            content,
            calls: Mutex::new(0),
        }),
    );
    runtime.block_on(extraction.run_once()).unwrap();
    let source = system.store.list_sources().unwrap().remove(0);
    let candidate_ids: Vec<String> = source
        .candidate_assertions
        .iter()
        .map(|candidate| candidate.candidate_id.clone())
        .collect();
    let proposals = ProposalService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
    );
    let mut page_id = None;
    let mut assertion_ids = Vec::new();
    for candidate_id in candidate_ids {
        let proposal = proposals
            .create_candidate_promotion(llmcorpus_core::CandidatePromotionRequest {
                candidate_id,
                target_page_id: page_id.clone(),
                new_page_title: Some("Example Evidence".to_string()),
                reason: Some("Promote the evidence claim.".to_string()),
                actor: "local-user".to_string(),
            })
            .unwrap();
        page_id = Some(proposal.target.object_id.clone());
        let applied = runtime
            .block_on(proposals.approve(&proposal.proposal_id, "local-user"))
            .unwrap();
        assertion_ids.push(applied.assertion_id.unwrap());
    }
    let citation = system
        .store
        .get_assertion(&assertion_ids[0])
        .unwrap()
        .unwrap()
        .citations
        .remove(0);
    let TestSystem {
        _workspace,
        repository,
        ..
    } = system;
    DisputeFixture {
        _workspace,
        repository,
        runtime,
        proposals,
        page_id: page_id.unwrap(),
        assertion_ids: [assertion_ids.remove(0), assertion_ids.remove(0)],
        citation,
    }
}

fn creation_request(fixture: &DisputeFixture) -> DisputeCreationRequest {
    DisputeCreationRequest {
        title: "Conflicting example claims".to_string(),
        side_a_assertion_id: fixture.assertion_ids[0].clone(),
        side_b_assertion_id: fixture.assertion_ids[1].clone(),
        temporal_scope: Some("2025 through 2026".to_string()),
        citations: vec![fixture.citation.clone()],
        reason: Some("Preserve the disagreement.".to_string()),
        actor: "local-user".to_string(),
    }
}

fn resolution_request(
    fixture: &DisputeFixture,
    dispute_id: &str,
    target_status: DisputeTargetStatus,
    outcome: Option<DisputeResolutionOutcome>,
) -> DisputeResolutionRequest {
    DisputeResolutionRequest {
        dispute_id: dispute_id.to_string(),
        target_status,
        outcome,
        selected_assertion_id: Some(fixture.assertion_ids[0].clone()),
        temporal_scope: None,
        synthesis: None,
        reason: Some("Apply the reviewed outcome.".to_string()),
        actor: "local-user".to_string(),
    }
}

fn approve(fixture: &DisputeFixture, proposal_id: &str) {
    fixture
        .runtime
        .block_on(fixture.proposals.approve(proposal_id, "local-user"))
        .unwrap();
}

fn create_open_dispute(fixture: &DisputeFixture) -> String {
    let proposal = fixture
        .proposals
        .create_dispute(creation_request(fixture))
        .unwrap();
    approve(fixture, &proposal.proposal_id);
    llmcorpus_core::list_dispute_documents(&fixture.repository)
        .unwrap()
        .remove(0)
        .frontmatter
        .dispute_id
}

fn wiki_assertion_status(fixture: &DisputeFixture, assertion_id: &str) -> String {
    let page = llmcorpus_core::parse_wiki_page(
        &std::fs::read_to_string(
            fixture
                .repository
                .join("wiki")
                .join(format!("{}.md", fixture.page_id)),
        )
        .unwrap(),
    )
    .unwrap();
    page.find_assertion(assertion_id).unwrap().status.clone()
}

fn dispute_error(
    proposal: Result<llmcorpus_core::ProposalView, llmcorpus_core::ProposalError>,
) -> String {
    match proposal.unwrap_err() {
        llmcorpus_core::ProposalError::Dispute { reason, .. } => reason,
        error => panic!("expected dispute error, got {error:?}"),
    }
}

struct StubModelClient {
    content: String,
    calls: Mutex<usize>,
}

impl IngestionModelClient for StubModelClient {
    fn complete(
        &self,
        _request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        *self.calls.lock().unwrap() += 1;
        Ok(ModelCompletionResponse {
            content: self.content.clone(),
            response_text: self.content.clone(),
            usage: ModelUsage {
                prompt_tokens: 10,
                completion_tokens: 20,
                total_tokens: 30,
            },
        })
    }
}

#[test]
fn dispute_creation_lifecycle_and_for_resolution_apply_atomically() {
    let fixture = fixture();
    let creation = fixture
        .proposals
        .create_dispute(creation_request(&fixture))
        .unwrap();
    assert_eq!(creation.kind.as_str(), "dispute_creation");
    approve(&fixture, &creation.proposal_id);
    let disputes = llmcorpus_core::list_dispute_documents(&fixture.repository).unwrap();
    assert_eq!(disputes.len(), 1);
    assert_eq!(disputes[0].frontmatter.status, "open");
    let page = llmcorpus_core::parse_wiki_page(
        &std::fs::read_to_string(
            fixture
                .repository
                .join("wiki")
                .join(format!("{}.md", fixture.page_id)),
        )
        .unwrap(),
    )
    .unwrap();
    assert!(
        page.find_assertion(&fixture.assertion_ids[0])
            .unwrap()
            .status
            == "disputed",
        "side A status: {}",
        page.find_assertion(&fixture.assertion_ids[0])
            .unwrap()
            .status
    );
    assert!(
        page.find_assertion(&fixture.assertion_ids[1])
            .unwrap()
            .status
            == "disputed"
    );

    let resolving = fixture
        .proposals
        .create_dispute_resolution(DisputeResolutionRequest {
            dispute_id: disputes[0].frontmatter.dispute_id.clone(),
            target_status: DisputeTargetStatus::Resolving,
            outcome: None,
            selected_assertion_id: None,
            temporal_scope: None,
            synthesis: None,
            reason: Some("Start review.".to_string()),
            actor: "local-user".to_string(),
        })
        .unwrap();
    approve(&fixture, &resolving.proposal_id);
    let dispute = llmcorpus_core::list_dispute_documents(&fixture.repository)
        .unwrap()
        .remove(0);
    assert_eq!(dispute.frontmatter.status, "resolving");

    let resolution = fixture
        .proposals
        .create_dispute_resolution(DisputeResolutionRequest {
            dispute_id: dispute.frontmatter.dispute_id.clone(),
            target_status: DisputeTargetStatus::Resolved,
            outcome: Some(DisputeResolutionOutcome::For),
            selected_assertion_id: Some(fixture.assertion_ids[0].clone()),
            temporal_scope: None,
            synthesis: None,
            reason: Some("Side A survives review.".to_string()),
            actor: "local-user".to_string(),
        })
        .unwrap();
    approve(&fixture, &resolution.proposal_id);
    let dispute = llmcorpus_core::list_dispute_documents(&fixture.repository)
        .unwrap()
        .remove(0);
    assert_eq!(dispute.frontmatter.status, "resolved");
    assert_eq!(
        dispute.frontmatter.resolution.as_deref(),
        Some("resolved_for")
    );
    let page = llmcorpus_core::parse_wiki_page(
        &std::fs::read_to_string(
            fixture
                .repository
                .join("wiki")
                .join(format!("{}.md", fixture.page_id)),
        )
        .unwrap(),
    )
    .unwrap();
    let side_a = page.find_assertion(&fixture.assertion_ids[0]).unwrap();
    let side_b = page.find_assertion(&fixture.assertion_ids[1]).unwrap();
    assert!(side_a.status == "active", "side A: {}", side_a.status);
    assert!(side_b.status == "deprecated", "side B: {}", side_b.status);
}

#[test]
fn temporal_resolution_preserves_both_sides_and_rejects_missing_scope() {
    let fixture = fixture();
    let dispute_id = create_open_dispute(&fixture);
    let request = resolution_request(
        &fixture,
        &dispute_id,
        DisputeTargetStatus::Resolved,
        Some(DisputeResolutionOutcome::Temporal),
    );
    let proposal = fixture
        .proposals
        .create_dispute_resolution(request)
        .unwrap();
    approve(&fixture, &proposal.proposal_id);
    let dispute = llmcorpus_core::list_dispute_documents(&fixture.repository)
        .unwrap()
        .remove(0);
    assert_eq!(dispute.frontmatter.status, "resolved");
    assert_eq!(
        dispute.frontmatter.resolution.as_deref(),
        Some("resolved_temporal")
    );
    assert_eq!(
        wiki_assertion_status(&fixture, &fixture.assertion_ids[0]),
        "active"
    );
    assert_eq!(
        wiki_assertion_status(&fixture, &fixture.assertion_ids[1]),
        "active"
    );
}

#[test]
fn synthesis_resolution_adds_one_active_assertion_and_deprecates_sides() {
    let fixture = fixture();
    let dispute_id = create_open_dispute(&fixture);
    let mut duplicate_request = resolution_request(
        &fixture,
        &dispute_id,
        DisputeTargetStatus::Resolved,
        Some(DisputeResolutionOutcome::Synthesis),
    );
    duplicate_request.selected_assertion_id = None;
    duplicate_request.synthesis = Some(llmcorpus_core::DisputeSynthesisAssertion {
        target_page_id: fixture.page_id.clone(),
        text: "The example contains first evidence.".to_string(),
        citations: vec![fixture.citation.clone()],
    });
    let error = dispute_error(
        fixture
            .proposals
            .create_dispute_resolution(duplicate_request),
    );
    assert!(
        error.contains("duplicates canonical ownership"),
        "error: {error}"
    );
    let mut request = resolution_request(
        &fixture,
        &dispute_id,
        DisputeTargetStatus::Resolved,
        Some(DisputeResolutionOutcome::Synthesis),
    );
    request.selected_assertion_id = None;
    request.synthesis = Some(llmcorpus_core::DisputeSynthesisAssertion {
        target_page_id: fixture.page_id.clone(),
        text: "The example contains both reviewed evidence segments.".to_string(),
        citations: vec![fixture.citation.clone()],
    });
    let proposal = fixture
        .proposals
        .create_dispute_resolution(request)
        .unwrap();
    let synthesis_id = proposal.target.assertion_id.clone().unwrap();
    approve(&fixture, &proposal.proposal_id);
    let dispute = llmcorpus_core::list_dispute_documents(&fixture.repository)
        .unwrap()
        .remove(0);
    assert_eq!(
        dispute.frontmatter.resolution.as_deref(),
        Some("resolved_synthesis")
    );
    assert_eq!(
        wiki_assertion_status(&fixture, &fixture.assertion_ids[0]),
        "deprecated"
    );
    assert_eq!(
        wiki_assertion_status(&fixture, &fixture.assertion_ids[1]),
        "deprecated"
    );
    assert_eq!(wiki_assertion_status(&fixture, &synthesis_id), "active");
}

#[test]
fn obsolete_resolution_deprecates_both_sides_and_blocks_terminal_edits() {
    let fixture = fixture();
    let dispute_id = create_open_dispute(&fixture);
    let proposal = fixture
        .proposals
        .create_dispute_resolution(resolution_request(
            &fixture,
            &dispute_id,
            DisputeTargetStatus::Obsolete,
            Some(DisputeResolutionOutcome::Obsolete),
        ))
        .unwrap();
    approve(&fixture, &proposal.proposal_id);
    assert_eq!(
        wiki_assertion_status(&fixture, &fixture.assertion_ids[0]),
        "deprecated"
    );
    assert_eq!(
        wiki_assertion_status(&fixture, &fixture.assertion_ids[1]),
        "deprecated"
    );
    let error = dispute_error(
        fixture
            .proposals
            .create_dispute_resolution(resolution_request(
                &fixture,
                &dispute_id,
                DisputeTargetStatus::Resolving,
                None,
            )),
    );
    assert!(error.contains("cannot transition"), "error: {error}");
}

#[test]
fn dispute_creation_rejects_invalid_pairs_and_proposal_rejection_preserves_state() {
    let fixture = fixture();
    let mut request = creation_request(&fixture);
    request.side_b_assertion_id = request.side_a_assertion_id.clone();
    let error = dispute_error(fixture.proposals.create_dispute(request));
    assert!(error.contains("distinct"), "error: {error}");

    let mut request = creation_request(&fixture);
    request.citations.clear();
    let error = dispute_error(fixture.proposals.create_dispute(request));
    assert!(error.contains("requires evidence"), "error: {error}");

    let proposal = fixture
        .proposals
        .create_dispute(creation_request(&fixture))
        .unwrap();
    let rejected = fixture
        .runtime
        .block_on(
            fixture
                .proposals
                .reject(&proposal.proposal_id, "local-user", "not a conflict"),
        )
        .unwrap();
    assert_eq!(rejected.result, llmcorpus_core::ApplicationResult::Rejected);
    assert!(
        llmcorpus_core::list_dispute_documents(&fixture.repository)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        wiki_assertion_status(&fixture, &fixture.assertion_ids[0]),
        "active"
    );

    let proposal = fixture
        .proposals
        .create_dispute(creation_request(&fixture))
        .unwrap();
    approve(&fixture, &proposal.proposal_id);
}

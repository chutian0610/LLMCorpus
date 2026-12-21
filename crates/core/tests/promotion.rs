use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use llmcorpus_core::{
    ApplicationResult, ApplyFault, CandidateAreaHint, CandidateAreaPromotionRequest,
    CandidatePromotionRequest, CitationReference, Config, ExtractionService, IngestionModelClient,
    MemoryStorage, ModelCompletionRequest, ModelCompletionResponse, ModelUsage, ProposalError,
    ProposalService, ProposalStatus, RawBlobStorage, RawIngestionService, RuntimeStore,
    initialize_repository, parse_area_page, render_source_page,
};
use serde_json::{Value, json};
use tempfile::TempDir;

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

fn ingest_and_extract(system: &TestSystem) -> (String, Vec<String>) {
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
        "candidate_classifications": ["technical-reference"]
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
    let candidate_ids = source
        .candidate_assertions
        .iter()
        .map(|candidate| candidate.candidate_id.clone())
        .collect();
    (source.source_id, candidate_ids)
}

fn proposal_service(system: &TestSystem) -> ProposalService {
    ProposalService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
    )
}

fn commit_count(system: &TestSystem) -> usize {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args(["rev-list", "--count", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap()
}

fn git_output(system: &TestSystem, arguments: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args(arguments)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn promotion_request(candidate_id: &str) -> CandidatePromotionRequest {
    CandidatePromotionRequest {
        candidate_id: candidate_id.to_string(),
        target_page_id: None,
        new_page_title: Some("Example Evidence".to_string()),
        reason: Some("Promote the first evidence claim.".to_string()),
        actor: "local-user".to_string(),
    }
}

fn add_candidate_area_hint(system: &TestSystem, source_id: &str, title: &str) -> String {
    let mut source = system.store.get_source(source_id).unwrap().unwrap();
    let chunk = system
        .store
        .chunks_for_set(&source.chunk_set_id)
        .unwrap()
        .remove(0);
    let candidate_area_id = llmcorpus_core::StableId::generate("carea_")
        .unwrap()
        .as_str()
        .to_string();
    source.candidate_area_hints.push(CandidateAreaHint {
        candidate_area_id: candidate_area_id.clone(),
        title: title.to_string(),
        aliases: vec!["Distribution".to_string()],
        confidence: 0.8,
        inclusion_criteria: "Evidence about consensus or replication.".to_string(),
        citations: vec![CitationReference {
            chunk_set_id: chunk.chunk_set_id,
            chunk_id: chunk.chunk_id,
            content_sha256: chunk.content_sha256,
        }],
        extraction_record_id: source.extraction_record_id.clone(),
        lifecycle_status: "new".to_string(),
        promoted_area_id: None,
    });
    std::fs::write(
        system
            .repository
            .join("sources")
            .join(format!("{source_id}.md")),
        render_source_page(&source),
    )
    .unwrap();
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args(["add", &format!("sources/{source_id}.md")])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            "test(areas): add candidate hint",
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    system.store.save_source(&source).unwrap();
    candidate_area_id
}

fn area_promotion_request(candidate_area_id: &str) -> CandidateAreaPromotionRequest {
    CandidateAreaPromotionRequest {
        candidate_area_id: candidate_area_id.to_string(),
        target_area_id: None,
        reason: Some("Confirm the extracted area.".to_string()),
        actor: "local-user".to_string(),
    }
}

fn assignment_request(object_id: &str) -> llmcorpus_core::AreaAssignmentRequest {
    llmcorpus_core::AreaAssignmentRequest {
        object_id: object_id.to_string(),
        primary_area_id: None,
        topics: vec!["consensus".to_string()],
        reason: Some("Review this classification.".to_string()),
        actor: "local-user".to_string(),
    }
}

#[test]
fn promoting_a_candidate_area_creates_an_atomic_area_page() {
    let system = test_system();
    let (source_id, _) = ingest_and_extract(&system);
    let candidate_area_id = add_candidate_area_hint(&system, &source_id, "Distributed Systems");
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_area_promotion(area_promotion_request(&candidate_area_id))
        .unwrap();
    assert_eq!(proposal.target.object_type, "area_page");
    assert!(proposal.target.new_object);
    assert_eq!(
        proposal.target.candidate_status_before.as_deref(),
        Some("new")
    );

    let before = commit_count(&system);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Applied);
    assert_eq!(commit_count(&system), before + 1);
    let area_path = system
        .repository
        .join("areas")
        .join(format!("{}.md", outcome.object_id.clone().unwrap()));
    let area = parse_area_page(&std::fs::read_to_string(area_path).unwrap()).unwrap();
    assert_eq!(area.frontmatter.title, "Distributed Systems");
    assert_eq!(area.frontmatter.aliases, vec!["Distribution"]);
    assert_eq!(area.frontmatter.status, "active");
    assert_eq!(area.candidate_lineage.len(), 1);
    assert_eq!(area.candidate_lineage[0].source_id, source_id);
    let source = system.store.get_source(&source_id).unwrap().unwrap();
    assert_eq!(source.candidate_area_hints[0].lifecycle_status, "accepted");
    assert_eq!(
        source.candidate_area_hints[0].promoted_area_id,
        outcome.object_id
    );

    let replay = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(replay.result, ApplicationResult::Applied);
    assert_eq!(replay.commit, outcome.commit);
}

#[test]
fn duplicate_area_names_require_explicit_existing_confirmation() {
    let system = test_system();
    let (source_id, _) = ingest_and_extract(&system);
    let first_hint = add_candidate_area_hint(&system, &source_id, "Distributed Systems");
    let service = proposal_service(&system);
    let first = service
        .create_candidate_area_promotion(area_promotion_request(&first_hint))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime
        .block_on(service.approve(&first.proposal_id, "local-user"))
        .unwrap();
    let area_id = first.target.object_id.clone();
    let second_hint = add_candidate_area_hint(&system, &source_id, "distributed systems");

    let duplicate = service.create_candidate_area_promotion(area_promotion_request(&second_hint));
    assert!(matches!(
        duplicate,
        Err(ProposalError::CandidateArea { reason, .. }) if reason.contains("duplicates Area")
    ));

    let mut request = area_promotion_request(&second_hint);
    request.target_area_id = Some(area_id.clone());
    let confirmation = service.create_candidate_area_promotion(request).unwrap();
    assert_eq!(confirmation.target.object_id, area_id);
    assert!(!confirmation.target.new_object);
    let outcome = runtime
        .block_on(service.approve(&confirmation.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Applied);
    let area_id = outcome.object_id.clone().unwrap();
    let area = parse_area_page(
        &std::fs::read_to_string(
            system
                .repository
                .join("areas")
                .join(format!("{area_id}.md")),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(area.candidate_lineage.len(), 2);
}

#[test]
fn area_promotion_replay_repairs_the_index_without_a_second_commit() {
    let system = test_system();
    let (source_id, _) = ingest_and_extract(&system);
    let candidate_area_id = add_candidate_area_hint(&system, &source_id, "Distributed Systems");
    let base = proposal_service(&system);
    let proposal = base
        .create_candidate_area_promotion(area_promotion_request(&candidate_area_id))
        .unwrap();
    let service = ProposalService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
    )
    .with_apply_fault(ApplyFault::AfterCommitBeforeIndex);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let failed = runtime.block_on(service.approve(&proposal.proposal_id, "local-user"));
    assert!(failed.is_err());
    let before = commit_count(&system);
    let repaired = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(repaired.result, ApplicationResult::Applied);
    assert_eq!(commit_count(&system), before);
    assert!(
        system
            .store
            .get_object(&proposal.target.object_id)
            .unwrap()
            .is_some()
    );
}

#[test]
fn area_assignment_changes_source_classification_without_moving_it() {
    let system = test_system();
    let (source_id, _) = ingest_and_extract(&system);
    let hint = add_candidate_area_hint(&system, &source_id, "Distributed Systems");
    let service = proposal_service(&system);
    let area_proposal = service
        .create_candidate_area_promotion(area_promotion_request(&hint))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let area = runtime
        .block_on(service.approve(&area_proposal.proposal_id, "local-user"))
        .unwrap();
    let area_id = area.object_id.clone().unwrap();
    let source_path = system
        .repository
        .join("sources")
        .join(format!("{source_id}.md"));
    let mut request = assignment_request(&source_id);
    request.primary_area_id = Some(area_id.clone());
    request.topics = vec!["consensus".to_string(), "replication".to_string()];
    let proposal = service.create_area_assignment(request).unwrap();
    assert_eq!(proposal.kind.as_str(), "area_assignment");
    let outcome = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Applied);
    let source =
        llmcorpus_core::parse_source_manifest(&std::fs::read_to_string(&source_path).unwrap())
            .unwrap();
    assert_eq!(source.source.source_id, source_id);
    assert_eq!(source.source.primary_area_id, Some(area_id));
    assert_eq!(source.source.topics, vec!["consensus", "replication"]);
}

#[test]
fn wiki_assignment_keeps_the_stable_page_path_and_allows_empty_area() {
    let system = test_system();
    let (_, _) = ingest_and_extract(&system);
    let page_id = "page_01EXAMPLEULID00000000";
    let page_path = system.repository.join("wiki").join(format!("{page_id}.md"));
    std::fs::write(
        &page_path,
        "---\npage_id: page_01EXAMPLEULID00000000\ntitle: Related Topic\nlanguage: en\nprimary_area: null\ntopics: []\nsensitivity: local-only\nstatus: active\ncreated_at: 2026-12-17T00:00:00Z\nupdated_at: 2026-12-17T00:00:00Z\n---\n\n# Related Topic\n\n## Summary\n\nTopic summary.\n\n## Assertions\n\n_None_\n\n## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n\n## Sources\n\n_None_\n",
    ).unwrap();
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args(["add", &format!("wiki/{page_id}.md")])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            "test(wiki): add page",
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let service = proposal_service(&system);
    let proposal = service
        .create_area_assignment(assignment_request(page_id))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Applied);
    let page =
        llmcorpus_core::parse_wiki_page(&std::fs::read_to_string(&page_path).unwrap()).unwrap();
    assert_eq!(page.frontmatter.page_id, page_id);
    assert!(page.frontmatter.primary_area.is_none());
    assert_eq!(page.frontmatter.topics, vec!["consensus"]);
}

fn error_details(error: &ProposalError) -> Vec<String> {
    error.details()
}

#[test]
fn approving_a_proposal_promotes_one_candidate_into_one_canonical_assertion() {
    let system = test_system();
    let (source_id, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    assert_eq!(proposal.status, ProposalStatus::Proposed);
    assert_eq!(
        proposal.candidate_id.as_deref(),
        Some(candidate_id.as_str())
    );
    assert_eq!(proposal.affected_ids.len(), 2);

    let before = commit_count(&system);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Applied);
    assert_eq!(outcome.status, ProposalStatus::Applied);
    assert!(outcome.commit.is_some());
    assert_eq!(
        commit_count(&system),
        before + 1,
        "approval creates one commit"
    );

    let page_id = outcome.object_id.unwrap();
    let page =
        std::fs::read_to_string(system.repository.join("wiki").join(format!("{page_id}.md")))
            .unwrap();
    assert_eq!(page.matches("^as_").count(), 1, "page: {page}");
    assert!(page.contains("The example contains first evidence."));

    let source = std::fs::read_to_string(
        system
            .repository
            .join("sources")
            .join(format!("{source_id}.md")),
    )
    .unwrap();
    assert!(
        source.contains("lifecycle_status: accepted"),
        "source: {source}"
    );
    assert!(
        source.contains(outcome.assertion_id.as_ref().unwrap()),
        "source: {source}"
    );

    let assertions = system.store.list_assertions().unwrap();
    assert_eq!(assertions.len(), 1);
    assert_eq!(
        assertions[0].candidate_id.as_deref(),
        Some(candidate_id.as_str())
    );
    assert_eq!(assertions[0].page_id, page_id);
    assert_eq!(assertions[0].evidence_chunk_ids.len(), 1);
    let objects = system.store.list_objects().unwrap();
    assert_eq!(objects.len(), 2);
    let page = objects
        .iter()
        .find(|object| object.object_type == "wiki_page")
        .unwrap();
    assert_eq!(page.object_id, page_id);
    assert_eq!(page.file_path, format!("wiki/{page_id}.md"));
}

#[test]
fn a_new_wiki_page_and_its_first_assertion_are_applied_in_one_atomic_commit() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    let before = commit_count(&system);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    let commit = outcome.commit.unwrap();
    let changed = git_output(&system, &["show", "--name-only", "--format=", &commit]);
    let changed: Vec<&str> = changed
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(changed.len(), 3, "changed files: {changed:?}");
    assert!(
        changed
            .iter()
            .any(|path| path.starts_with("wiki/") && path.ends_with(".md")),
        "changed files: {changed:?}"
    );
    assert!(
        changed
            .iter()
            .any(|path| path.starts_with("sources/") && path.ends_with(".md")),
        "changed files: {changed:?}"
    );
    assert!(
        changed
            .iter()
            .any(|path| path.starts_with("proposals/") && path.ends_with(".md")),
        "changed files: {changed:?}"
    );
    assert_eq!(commit_count(&system), before + 1);
}

#[test]
fn replaying_an_applied_proposal_does_not_create_a_second_commit() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let first = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    let after_first = commit_count(&system);
    let second = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(second.result, ApplicationResult::Applied);
    assert_eq!(second.commit, first.commit);
    assert_eq!(
        commit_count(&system),
        after_first,
        "replay stays idempotent"
    );
    assert_eq!(system.store.list_assertions().unwrap().len(), 1);
}

#[test]
fn a_crash_between_commit_and_index_update_recovers_without_a_second_commit() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system).with_apply_fault(ApplyFault::AfterCommitBeforeIndex);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let failure = runtime.block_on(service.approve(&proposal.proposal_id, "local-user"));
    assert!(failure.is_err(), "the injected failure surfaces");
    let after_crash = commit_count(&system);
    assert!(system.store.list_assertions().unwrap().is_empty());

    let repository = system.repository.clone();
    let runtime_home = system.config.runtime.home.clone();
    let runtime_config = system.config.clone();
    let reopened_store = {
        drop(system.store);
        RuntimeStore::open(&runtime_home).unwrap()
    };
    let recovered =
        ProposalService::new(repository.clone(), runtime_config, reopened_store.clone());
    let outcome = runtime
        .block_on(recovered.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Applied);
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(&repository)
        .args(["rev-list", "--count", "HEAD"])
        .output()
        .unwrap();
    let final_commit_count: usize = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap();
    assert_eq!(final_commit_count, after_crash, "recovery adds no commit");
    assert_eq!(reopened_store.list_assertions().unwrap().len(), 1);
    let proposals = recovered.list(None, None).unwrap();
    assert_eq!(proposals[0].status, ProposalStatus::Applied);
    assert!(proposals[0].application_commit.is_some());
}

#[test]
fn revalidation_rejects_a_proposal_whose_evidence_is_stale() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    let chunk = system.store.list_chunks().unwrap().remove(0);
    let connection =
        rusqlite::Connection::open(system.config.runtime.home.join("index.sqlite3")).unwrap();
    connection
        .execute(
            "UPDATE chunks SET text = 'tampered evidence' WHERE chunk_id = ?1",
            [&chunk.chunk_id],
        )
        .unwrap();
    let before = commit_count(&system);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let error = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap_err();
    let details = error_details(&error).join("; ");
    assert!(details.contains("hash mismatch"), "details: {details}");
    assert_eq!(
        commit_count(&system),
        before,
        "a stale proposal applies nothing"
    );
    assert!(system.store.list_assertions().unwrap().is_empty());
    let proposals = service.list(None, None).unwrap();
    assert_eq!(proposals[0].validation_result.as_deref(), Some("failed"));
    assert!(!proposals[0].validation_errors.is_empty());
}

#[test]
fn a_failed_application_leaves_head_and_derived_indexes_coherent() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    std::fs::write(system.repository.join(".git/index.lock"), "").unwrap();
    let before = commit_count(&system);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let error = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap_err();
    assert!(error.to_string().contains("could not be applied"));
    std::fs::remove_file(system.repository.join(".git/index.lock")).unwrap();
    assert_eq!(
        commit_count(&system),
        before,
        "a failed application adds no commit"
    );
    assert!(system.store.list_assertions().unwrap().is_empty());
    let proposals = service.list(None, None).unwrap();
    assert_eq!(proposals[0].status, ProposalStatus::Failed);
    let status = git_output(&system, &["status", "--porcelain"]);
    assert!(
        status.contains("proposals/"),
        "the failure record stays inspectable: {status}"
    );
}

#[test]
fn rejecting_a_proposal_preserves_the_candidate_and_the_proposal_history() {
    let system = test_system();
    let (source_id, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(service.reject(&proposal.proposal_id, "local-user", "not yet"))
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Rejected);
    assert_eq!(outcome.status, ProposalStatus::Rejected);

    let proposals = service
        .list(
            None,
            Some(llmcorpus_core::ProposalKind::CandidateAssertionPromotion),
        )
        .unwrap();
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0].status, ProposalStatus::Rejected);
    assert_eq!(
        proposals[0].candidate_id.as_deref(),
        Some(candidate_id.as_str())
    );

    let source = std::fs::read_to_string(
        system
            .repository
            .join("sources")
            .join(format!("{source_id}.md")),
    )
    .unwrap();
    assert!(source.contains("lifecycle_status: new"), "source: {source}");
    assert!(source.contains(&candidate_id), "source: {source}");
    assert!(system.store.list_assertions().unwrap().is_empty());
}

#[test]
fn proposals_are_listed_by_status_and_kind() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    let proposed = service.list(Some(ProposalStatus::Proposed), None).unwrap();
    assert_eq!(proposed.len(), 1);
    assert_eq!(
        proposed[0].kind,
        llmcorpus_core::ProposalKind::CandidateAssertionPromotion
    );
    let applied = service.list(Some(ProposalStatus::Applied), None).unwrap();
    assert!(applied.is_empty());
    let other_kind = service
        .list(None, Some(llmcorpus_core::ProposalKind::HumanEdit))
        .unwrap();
    assert!(other_kind.is_empty());
}

#[test]
fn a_candidate_assertion_is_promoted_only_once() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    let second = service.create_candidate_promotion(promotion_request(&candidate_id));
    assert!(
        second.is_err(),
        "an accepted candidate cannot be proposed twice"
    );
    let assertions = system.store.list_assertions().unwrap();
    assert_eq!(assertions.len(), 1);
}

#[test]
fn two_candidates_from_one_source_are_promoted_into_one_page() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    assert_eq!(candidate_ids.len(), 2);
    let service = proposal_service(&system);
    let runtime = tokio::runtime::Runtime::new().unwrap();

    let first = service
        .create_candidate_promotion(promotion_request(&candidate_ids[0]))
        .unwrap();
    let first_outcome = runtime
        .block_on(service.approve(&first.proposal_id, "local-user"))
        .unwrap();
    let page_id = first_outcome.object_id.unwrap();

    let second = service
        .create_candidate_promotion(CandidatePromotionRequest {
            candidate_id: candidate_ids[1].clone(),
            target_page_id: Some(page_id.clone()),
            new_page_title: None,
            reason: None,
            actor: "local-user".to_string(),
        })
        .unwrap();
    let second_outcome = runtime
        .block_on(service.approve(&second.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(second_outcome.result, ApplicationResult::Applied);

    let page =
        std::fs::read_to_string(system.repository.join("wiki").join(format!("{page_id}.md")))
            .unwrap();
    assert_eq!(page.matches("^as_").count(), 2, "page: {page}");
    let assertions = system.store.list_assertions().unwrap();
    assert_eq!(assertions.len(), 2);
    assert_eq!(assertions[0].page_id, page_id);
    assert_eq!(assertions[1].page_id, page_id);
}

#[test]
fn a_candidate_marked_as_a_suspected_duplicate_cannot_be_proposed() {
    let system = test_system();
    let (source_id, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let source_path = system
        .repository
        .join("sources")
        .join(format!("{source_id}.md"));
    let content = std::fs::read_to_string(&source_path).unwrap();
    let marked = content.replace(
        "lifecycle_status: new",
        "lifecycle_status: suspected_duplicate",
    );
    std::fs::write(&source_path, marked).unwrap();
    let service = proposal_service(&system);
    let error = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap_err();
    assert!(
        error.to_string().contains("suspected_duplicate"),
        "error: {error}"
    );
}

#[test]
fn an_existing_wiki_page_receives_the_promoted_assertion() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let page_id = "page_01EXAMPLEULID00000000";
    std::fs::write(
        system.repository.join(format!("wiki/{page_id}.md")),
        "---\npage_id: page_01EXAMPLEULID00000000\ntitle: Related Topic\nlanguage: en\nprimary_area: null\ntopics: []\nsensitivity: local-only\nstatus: active\ncreated_at: 2026-12-14T00:00:00Z\nupdated_at: 2026-12-14T00:00:00Z\n---\n\n# Related Topic\n\n## Summary\n\nTopic summary.\n\n## Assertions\n\n_None_\n\n## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n",
    )
    .unwrap();
    let service = proposal_service(&system);
    let request = CandidatePromotionRequest {
        candidate_id: candidate_id.clone(),
        target_page_id: Some(page_id.to_string()),
        new_page_title: None,
        reason: None,
        actor: "local-user".to_string(),
    };
    let proposal = service.create_candidate_promotion(request).unwrap();
    assert_eq!(proposal.target.object_id, page_id);
    assert!(!proposal.target.new_object);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(outcome.object_id.as_deref(), Some(page_id));
    let page =
        std::fs::read_to_string(system.repository.join("wiki").join(format!("{page_id}.md")))
            .unwrap();
    assert_eq!(page.matches("^as_").count(), 1, "page: {page}");
    assert!(page.contains("# Related Topic"));
}

#[test]
fn a_changed_target_page_makes_the_patch_ambiguous() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let page_id = "page_01EXAMPLEULID00000000";
    let page_path = system.repository.join(format!("wiki/{page_id}.md"));
    std::fs::write(
        &page_path,
        "---\npage_id: page_01EXAMPLEULID00000000\ntitle: Related Topic\nlanguage: en\nprimary_area: null\ntopics: []\nsensitivity: local-only\nstatus: active\ncreated_at: 2026-12-14T00:00:00Z\nupdated_at: 2026-12-14T00:00:00Z\n---\n\n# Related Topic\n\n## Summary\n\nTopic summary.\n\n## Assertions\n\n_None_\n\n## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n",
    )
    .unwrap();
    let service = proposal_service(&system);
    let request = CandidatePromotionRequest {
        candidate_id: candidate_id.clone(),
        target_page_id: Some(page_id.to_string()),
        new_page_title: None,
        reason: None,
        actor: "local-user".to_string(),
    };
    let proposal = service.create_candidate_promotion(request).unwrap();
    let changed = std::fs::read_to_string(&page_path)
        .unwrap()
        .replace("Topic summary.", "Topic summary changed by a reviewer.");
    std::fs::write(&page_path, changed).unwrap();
    let before = commit_count(&system);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let error = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap_err();
    let details = error_details(&error).join("; ");
    assert!(details.contains("ambiguous"), "details: {details}");
    assert_eq!(commit_count(&system), before);
    assert!(system.store.list_assertions().unwrap().is_empty());
    let proposals = service.list(None, None).unwrap();
    assert_eq!(proposals[0].status, ProposalStatus::Obsolete);
}

#[test]
fn a_canonical_assertion_is_not_copied_into_another_page() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let service = proposal_service(&system);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let other_page_id = "page_01EXAMPLEULID00000001";
    std::fs::write(
        system
            .repository
            .join("wiki")
            .join(format!("{other_page_id}.md")),
        "---\npage_id: page_01EXAMPLEULID00000001\ntitle: Another Topic\n---\n\n# Another Topic\n\n## Summary\n\nAnother summary.\n\n## Assertions\n\n### The example contains second evidence.\n\nThe example contains second evidence.\n\n^as_01EXAMPLEULID00000000001\n\n## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n\n## Sources\n\n_None_\n",
    )
    .unwrap();
    let second = service
        .create_candidate_promotion(CandidatePromotionRequest {
            candidate_id: candidate_ids[1].clone(),
            target_page_id: None,
            new_page_title: Some("Example Evidence".to_string()),
            reason: None,
            actor: "local-user".to_string(),
        })
        .unwrap();
    let error = runtime
        .block_on(service.approve(&second.proposal_id, "local-user"))
        .unwrap_err();
    let details = error_details(&error).join("; ");
    assert!(
        details.contains("already a canonical assertion on page"),
        "details: {details}"
    );
    assert!(system.store.list_assertions().unwrap().is_empty());
}

#[test]
fn the_applied_commit_records_the_proposal_and_the_approver() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_ids[0]))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    let message = git_output(
        &system,
        &["log", "-1", "--format=%B", &outcome.commit.unwrap()],
    );
    assert!(
        message.contains(&proposal.proposal_id),
        "message: {message}"
    );
    assert!(
        message.contains("approved_by: local-user"),
        "message: {message}"
    );
}

#[test]
fn the_promoted_page_links_its_source() {
    let system = test_system();
    let (source_id, candidate_ids) = ingest_and_extract(&system);
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_ids[0]))
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(service.approve(&proposal.proposal_id, "local-user"))
        .unwrap();
    let page = std::fs::read_to_string(
        system
            .repository
            .join("wiki")
            .join(format!("{}.md", outcome.object_id.unwrap())),
    )
    .unwrap();
    assert!(page.contains("## Sources"), "page: {page}");
    assert!(page.contains(&source_id), "page: {page}");
    let sections = [
        "## Summary",
        "## Assertions",
        "## Relationships",
        "## Disputes",
        "## Sources",
    ];
    let mut position = 0;
    for section in sections {
        let found = page[position..]
            .find(section)
            .unwrap_or_else(|| panic!("the page misses {section}: {page}"));
        position += found;
    }
}

#[test]
fn the_proposal_record_carries_reason_evidence_and_before_after_state() {
    let system = test_system();
    let (_, candidate_ids) = ingest_and_extract(&system);
    let candidate_id = candidate_ids[0].clone();
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_promotion(promotion_request(&candidate_id))
        .unwrap();
    assert!(proposal.reason.contains("first evidence claim"));
    assert!(proposal.evidence.contains(&candidate_id) || proposal.evidence.contains("chunk_"));
    assert!(proposal.before.contains("(absent)"));
    assert!(proposal.after.contains("## Assertions"));
    assert!(
        proposal
            .after
            .contains("The example contains first evidence.")
    );
    assert!(proposal.validation_hash.is_some());
    let file = std::fs::read_to_string(
        system
            .repository
            .join("proposals")
            .join(format!("{}.md", proposal.proposal_id)),
    )
    .unwrap();
    for section in [
        "## Reason",
        "## Evidence",
        "## Before",
        "## After",
        "## Validation",
        "## Application",
    ] {
        assert!(file.contains(section), "the proposal misses {section}");
    }
    let parsed: Value = serde_yaml::from_str(
        file.split("---\n")
            .nth(1)
            .expect("the proposal has frontmatter"),
    )
    .unwrap();
    assert_eq!(parsed["kind"], "candidate_assertion_promotion");
    assert_eq!(parsed["status"], "proposed");
    assert_eq!(
        parsed["target"]["assertion_id"],
        proposal.target.assertion_id.unwrap()
    );
}

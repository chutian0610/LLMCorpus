use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use llmcorpus_core::{
    ApplicationResult, CandidateRelationshipPromotionRequest, Config, ExtractionService,
    GraphRequest, IngestionModelClient, KnowledgeIndex, MemoryStorage, ModelCompletionRequest,
    ModelCompletionResponse, ModelUsage, ProposalService, RawBlobStorage, RawIngestionService,
    RelationshipRecord, RuntimeStore, Sensitivity, WIKI_RELATION_TYPES, build_graph,
    initialize_repository,
};
use serde_json::{Value, json};
use tempfile::TempDir;

const FIRST_PAGE: &str = "page_01ARZ3NDEKTSV4RRFFQ69G5FAV";
const SECOND_PAGE: &str = "page_01ARZ3NDEKTSV4RRFFQ69G5FB";
const FIRST_TITLE: &str = "Example Evidence";
const SECOND_TITLE: &str = "Related Topic";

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
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    std::fs::write(
        repository.join("wiki").join(format!("{FIRST_PAGE}.md")),
        wiki_page(FIRST_PAGE, FIRST_TITLE),
    )
    .unwrap();
    std::fs::write(
        repository.join("wiki").join(format!("{SECOND_PAGE}.md")),
        wiki_page(SECOND_PAGE, SECOND_TITLE),
    )
    .unwrap();
    std::fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nFirst evidence.\n\n## Details\n\nSecond evidence.\n",
    )
    .unwrap();
    commit_all(&repository, "chore(test): seed the knowledge base");
    TestSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

fn commit_all(repository: &PathBuf, message: &str) {
    for arguments in [
        vec!["add", "-A"],
        vec![
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            message,
        ],
    ] {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(repository)
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success());
    }
}

fn commit_count(repository: &PathBuf) -> usize {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["rev-list", "--count", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap()
}

fn commit_files(repository: &PathBuf, commit: &str) -> Vec<String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["show", "--name-only", "--format=", commit])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

fn wiki_page(page_id: &str, title: &str) -> String {
    format!(
        "---\npage_id: {page_id}\ntitle: {title}\nlanguage: en\nsensitivity: local-only\nstatus: active\ncreated_at: 2026-01-01T00:00:00Z\nupdated_at: 2026-01-01T00:00:00Z\n---\n\n# {title}\n\n## Summary\n\nThe governed summary of {title}.\n\n## Assertions\n\n_None_\n\n## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n\n## Sources\n\n_None_\n"
    )
}

fn proposal_service(system: &TestSystem) -> ProposalService {
    ProposalService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
    )
}

fn knowledge_index(system: &TestSystem) -> KnowledgeIndex {
    KnowledgeIndex::new(system.repository.clone(), system.store.clone())
}

struct StubModelClient {
    content: String,
}

impl IngestionModelClient for StubModelClient {
    fn complete(
        &self,
        _request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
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

/// Runs the ingestion and the extraction with a model output that holds one
/// candidate relationship between the two Wiki Pages.
async fn ingest_and_extract(system: &TestSystem, relation_type: &str) -> String {
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = RawIngestionService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
        storage,
    );
    ingestion.run_once().await.unwrap();
    let chunks = system.store.list_chunks().unwrap();
    let citation = json!({
        "chunk_set_id": chunks[0].chunk_set_id,
        "chunk_id": chunks[0].chunk_id,
        "content_sha256": chunks[0].content_sha256
    });
    let content = json!({
        "title": "Example Evidence",
        "source_reference": "example.md",
        "language": "en",
        "summary": "A concise governed summary.",
        "key_points": ["It supplies one stable evidence segment."],
        "structure": "A top-level heading followed by a details heading.",
        "candidate_assertions": [],
        "candidate_relationships": [{
            "from_page_title": FIRST_TITLE,
            "to_page_title": SECOND_TITLE,
            "relation_type": relation_type,
            "confidence": 0.7,
            "citations": [citation]
        }],
        "candidate_classifications": ["technical-reference"]
    })
    .to_string();
    let extraction = ExtractionService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
        Arc::new(StubModelClient { content }),
    );
    extraction.run_once().await.unwrap();
    let source = system.store.list_sources().unwrap().remove(0);
    source.candidate_relationships[0]
        .candidate_relationship_id
        .clone()
}

fn write_relationship(repository: &Path, relationship: &RelationshipRecord) {
    let directory = repository.join("relationships");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join(format!("{}.yaml", relationship.relationship_id)),
        serde_yaml::to_string(relationship).unwrap(),
    )
    .unwrap();
}

fn relationship(
    relationship_id: &str,
    from_object_id: &str,
    to_object_id: &str,
    relation_type: &str,
    status: &str,
) -> RelationshipRecord {
    RelationshipRecord {
        api_version: 1,
        relationship_id: relationship_id.to_string(),
        kind: "wiki".to_string(),
        from_id: from_object_id.to_string(),
        to_id: to_object_id.to_string(),
        relationship_type: relation_type.to_string(),
        status: status.to_string(),
        confidence: 0.8,
        evidence_assertion_ids: Vec::new(),
        evidence_chunk_ids: Vec::new(),
        created_from_candidate_relationship_id: format!("crel_{relationship_id}"),
        source_id: "src_01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
        extraction_id: "ext_01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
        created_at: "2026-01-01T00:00:00Z".to_string(),
        updated_at: "2026-01-01T00:00:00Z".to_string(),
    }
}

#[tokio::test]
async fn a_candidate_relationship_becomes_one_governed_relationship_record() {
    let system = test_system();
    let candidate_relationship_id = ingest_and_extract(&system, "supports").await;
    let service = proposal_service(&system);

    let proposal = service
        .create_candidate_relationship_promotion(CandidateRelationshipPromotionRequest {
            candidate_relationship_id: candidate_relationship_id.clone(),
            reason: Some("Promote the reviewed edge into the governed graph.".to_string()),
            actor: "reviewer".to_string(),
        })
        .unwrap();
    assert_eq!(
        proposal.kind,
        llmcorpus_core::ProposalKind::CandidateRelationshipPromotion
    );
    assert_eq!(proposal.status, llmcorpus_core::ProposalStatus::Proposed);
    assert_eq!(proposal.target.object_type, "relationship");
    assert!(proposal.target.file_path.is_some());
    assert!(proposal.affected_ids.contains(&candidate_relationship_id));
    assert!(proposal.affected_ids.contains(&FIRST_PAGE.to_string()));
    assert!(proposal.affected_ids.contains(&SECOND_PAGE.to_string()));
    assert_eq!(proposal.evidence_chunk_ids.len(), 1);

    let before = commit_count(&system.repository);
    let outcome = service
        .approve(&proposal.proposal_id, "reviewer")
        .await
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Applied);
    assert!(outcome.commit.is_some(), "the promotion creates one commit");
    assert_eq!(
        commit_count(&system.repository),
        before + 1,
        "the promotion creates exactly one commit"
    );

    let relationship_id = outcome.object_id.unwrap();
    let files = commit_files(&system.repository, outcome.commit.as_ref().unwrap());
    assert_eq!(
        files.len(),
        3,
        "the commit holds the record, the source page, and the proposal: {files:?}"
    );
    assert!(files.contains(&format!("relationships/{relationship_id}.yaml")));
    assert!(files.contains(&format!("proposals/{}.md", proposal.proposal_id)));
    let record_path = system
        .repository
        .join("relationships")
        .join(format!("{relationship_id}.yaml"));
    assert!(record_path.exists(), "one Relationship Record is created");
    let record =
        llmcorpus_core::parse_relationship(&std::fs::read_to_string(&record_path).unwrap())
            .unwrap();
    assert_eq!(record.relationship_id, relationship_id);
    assert_eq!(
        record.created_from_candidate_relationship_id,
        candidate_relationship_id
    );
    assert_eq!(record.from_id, FIRST_PAGE);
    assert_eq!(record.to_id, SECOND_PAGE);
    assert_eq!(record.relationship_type, "supports");
    assert_eq!(record.api_version, 1);
    assert_eq!(record.kind, "wiki");
    assert_eq!(record.status, "active");

    let source_page = std::fs::read_to_string(
        system
            .repository
            .join("sources")
            .join(format!("{}.md", proposal.source_id.unwrap())),
    )
    .unwrap();
    assert!(source_page.contains("lifecycle accepted"));
    assert!(source_page.contains(&relationship_id));

    let indexed = system.store.get_relationship(&relationship_id).unwrap();
    assert!(indexed.is_some(), "the derived index holds the record");
}

#[tokio::test]
async fn a_relation_type_outside_the_vocabulary_is_refused() {
    let system = test_system();
    let candidate_relationship_id = ingest_and_extract(&system, "duplicate_of").await;
    let error = proposal_service(&system)
        .create_candidate_relationship_promotion(CandidateRelationshipPromotionRequest {
            candidate_relationship_id,
            reason: None,
            actor: "reviewer".to_string(),
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("vocabulary"),
        "the vocabulary is enforced: {error}"
    );
}

#[tokio::test]
async fn every_controlled_relation_type_is_promotable() {
    for relation_type in WIKI_RELATION_TYPES {
        let system = test_system();
        let candidate_relationship_id = ingest_and_extract(&system, relation_type).await;
        let service = proposal_service(&system);
        let proposal = service
            .create_candidate_relationship_promotion(CandidateRelationshipPromotionRequest {
                candidate_relationship_id: candidate_relationship_id.clone(),
                reason: None,
                actor: "reviewer".to_string(),
            })
            .unwrap();
        let outcome = service
            .approve(&proposal.proposal_id, "reviewer")
            .await
            .unwrap();
        assert_eq!(outcome.result, ApplicationResult::Applied);
    }
}

#[tokio::test]
async fn a_candidate_relationship_with_an_unresolved_endpoint_is_refused() {
    let system = test_system();
    let candidate_relationship_id = ingest_and_extract(&system, "supports").await;
    let source = system.store.list_sources().unwrap().remove(0);
    let mut manifest = source;
    manifest.candidate_relationships[0].to_page_id = None;
    manifest.candidate_relationships[0].to_page_title = "Unknown Topic".to_string();
    let source_path = system
        .repository
        .join("sources")
        .join(format!("{}.md", manifest.source_id));
    std::fs::write(&source_path, llmcorpus_core::render_source_page(&manifest)).unwrap();

    let error = proposal_service(&system)
        .create_candidate_relationship_promotion(CandidateRelationshipPromotionRequest {
            candidate_relationship_id,
            reason: None,
            actor: "reviewer".to_string(),
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("does not resolve"),
        "an unresolved endpoint is refused: {error}"
    );
}

#[tokio::test]
async fn the_graph_returns_governed_edges_with_stable_ids() {
    let system = test_system();
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            FIRST_PAGE,
            SECOND_PAGE,
            "supports",
            "active",
        ),
    );
    commit_all(
        &system.repository,
        "feat(knowledge): record one relationship",
    );
    knowledge_index(&system).rebuild().unwrap();

    let graph = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();
    assert_eq!(graph.depth, 1);
    assert_eq!(graph.nodes.len(), 2);
    assert_eq!(graph.edges.len(), 1);
    assert_eq!(graph.edges[0].relationship_type, "supports");
    assert_eq!(graph.edges[0].status, "active");
    assert_eq!(
        graph.edges[0].relationship_id,
        "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV"
    );
    assert!(!graph.capped);
    assert!(graph.diagnostics.is_empty());
}

#[tokio::test]
async fn the_graph_applies_the_lifecycle_and_sensitivity_filters() {
    let system = test_system();
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            FIRST_PAGE,
            SECOND_PAGE,
            "supports",
            "deprecated",
        ),
    );
    commit_all(
        &system.repository,
        "feat(knowledge): record one relationship",
    );
    knowledge_index(&system).rebuild().unwrap();

    let graph = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();
    assert!(graph.edges.is_empty(), "a deprecated edge stays out");

    let mut request = GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly);
    request.statuses = vec!["deprecated".to_string()];
    let graph = build_graph(&system.store, &system.repository, &request).unwrap();
    assert_eq!(graph.edges.len(), 1, "the requested status is returned");
}

#[tokio::test]
async fn the_graph_hides_the_edges_of_a_more_sensitive_endpoint() {
    let system = test_system();
    std::fs::write(
        system
            .repository
            .join("wiki")
            .join(format!("{FIRST_PAGE}.md")),
        wiki_page(FIRST_PAGE, FIRST_TITLE)
            .replace("sensitivity: local-only", "sensitivity: public"),
    )
    .unwrap();
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            FIRST_PAGE,
            SECOND_PAGE,
            "supports",
            "active",
        ),
    );
    commit_all(
        &system.repository,
        "feat(knowledge): record one relationship",
    );
    knowledge_index(&system).rebuild().unwrap();

    let graph = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::Public),
    )
    .unwrap();
    assert!(graph.edges.is_empty(), "a local-only endpoint stays hidden");
    assert_eq!(graph.nodes.len(), 1);
}

#[tokio::test]
async fn a_source_relationship_uses_the_source_vocabulary() {
    let system = test_system();
    let source_id = "src_01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let other_source_id = "src_01ARZ3NDEKTSV4RRFFQ69G5FB";
    for id in [source_id, other_source_id] {
        let content = format!(
            "---\napi_version: 1\nsource_id: {id}\noriginal_raw_id: raw_{id}\nreadable_raw_id: raw_{id}\nchunk_set_id: chunkset_01ARZ3NDEKTSV4RRFFQ69G5FAV\ntitle: Source\nlifecycle_status: active\nextraction_status: completed\nextraction_record_id: ext_01ARZ3NDEKTSV4RRFFQ69G5FAV\nsummary: A source summary.\nkey_points: []\nstructure: One paragraph.\ncandidate_assertions: []\ncandidate_relationships: []\ncandidate_classifications: []\ncreated_at: 2026-01-01T00:00:00Z\nupdated_at: 2026-01-01T00:00:00Z\n---\n\n# Source\n\n## Summary\n\nA source summary.\n\n## Key Points\n\n_None_\n\n## Structure\n\nOne paragraph.\n\n## Candidate Assertions\n\n_None_\n\n## Candidate Relationships\n\n_None_\n\n## Related Wiki Pages\n\n_None_\n"
        );
        std::fs::write(
            system.repository.join("sources").join(format!("{id}.md")),
            content,
        )
        .unwrap();
    }
    let mut record = relationship(
        "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
        source_id,
        other_source_id,
        "supports",
        "active",
    );
    record.kind = "source".to_string();
    write_relationship(&system.repository, &record);
    commit_all(
        &system.repository,
        "feat(knowledge): record a source relationship",
    );
    knowledge_index(&system).rebuild().unwrap();

    assert!(
        llmcorpus_core::validate_relation_type("source", "supports").is_err(),
        "a wiki relation type is not a source relation type"
    );
    assert!(
        llmcorpus_core::validate_relation_type("source", "version_of").is_ok(),
        "version_of is a source relation type"
    );
}

#[tokio::test]
async fn the_graph_stops_at_the_node_limit() {
    let system = test_system();
    for index in 0..12 {
        let page_id = format!("page_01ARZ3NDEKTSV4RRFFQ69G5F{index:02}");
        std::fs::write(
            system.repository.join("wiki").join(format!("{page_id}.md")),
            wiki_page(&page_id, &format!("Page {index}")),
        )
        .unwrap();
    }
    for index in 0..12 {
        write_relationship(
            &system.repository,
            &relationship(
                &format!("rel_01ARZ3NDEKTSV4RRFFQ69G5F{index:02}"),
                FIRST_PAGE,
                &format!("page_01ARZ3NDEKTSV4RRFFQ69G5F{index:02}"),
                "related_to",
                "active",
            ),
        );
    }
    commit_all(
        &system.repository,
        "feat(knowledge): record many relationships",
    );
    knowledge_index(&system).rebuild().unwrap();

    let mut request = GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly);
    request.node_limit = 5;
    let graph = build_graph(&system.store, &system.repository, &request).unwrap();
    assert_eq!(graph.nodes.len(), 5, "the graph stops at the node limit");
    let node_ids: Vec<&str> = graph
        .nodes
        .iter()
        .map(|node| node.object_id.as_str())
        .collect();
    for edge in &graph.edges {
        assert!(
            node_ids.contains(&edge.from_id.as_str()) && node_ids.contains(&edge.to_id.as_str()),
            "every edge keeps both endpoints inside the graph: {edge:?}"
        );
    }
    assert!(graph.capped, "the cap is reported");
    assert!(
        graph
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.contains("node limit")),
        "the cap has an explicit diagnostic: {:?}",
        graph.diagnostics
    );
}

#[tokio::test]
async fn a_cyclic_graph_terminates_safely() {
    let system = test_system();
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            FIRST_PAGE,
            SECOND_PAGE,
            "related_to",
            "active",
        ),
    );
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FB",
            SECOND_PAGE,
            FIRST_PAGE,
            "related_to",
            "active",
        ),
    );
    commit_all(&system.repository, "feat(knowledge): record a cycle");
    knowledge_index(&system).rebuild().unwrap();

    let mut request = GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly);
    request.depth = 5;
    let graph = build_graph(&system.store, &system.repository, &request).unwrap();
    assert_eq!(graph.nodes.len(), 2, "the cycle does not repeat nodes");
    assert_eq!(graph.edges.len(), 2);
    assert!(!graph.capped);
    assert!(
        graph
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.contains("cycle")),
        "the cycle has an explicit diagnostic: {:?}",
        graph.diagnostics
    );
}

#[tokio::test]
async fn a_relationship_outside_the_vocabulary_is_rejected_with_a_diagnostic() {
    let system = test_system();
    let mut record = relationship(
        "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
        FIRST_PAGE,
        SECOND_PAGE,
        "duplicate_of",
        "active",
    );
    record.kind = "wiki".to_string();
    write_relationship(&system.repository, &record);
    commit_all(
        &system.repository,
        "feat(knowledge): record a wrong relationship",
    );
    knowledge_index(&system).rebuild().unwrap();

    let graph = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();
    assert!(graph.edges.is_empty(), "the wrong edge is not governed");
    assert!(
        graph
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.contains("vocabulary")),
        "the rejected record has a diagnostic: {:?}",
        graph.diagnostics
    );
    assert!(
        system.store.list_relationships().unwrap().is_empty(),
        "the rejected record never enters the derived index"
    );
}

#[tokio::test]
async fn a_malformed_relationship_is_skipped_with_a_diagnostic() {
    let system = test_system();
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            FIRST_PAGE,
            "page_01ARZ3NDEKTSV4RRFFQ69G5MISSING",
            "supports",
            "active",
        ),
    );
    commit_all(
        &system.repository,
        "feat(knowledge): record a broken relationship",
    );
    knowledge_index(&system).rebuild().unwrap();

    let graph = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();
    assert_eq!(graph.nodes.len(), 1, "the unknown endpoint is not a node");
    assert!(graph.edges.is_empty());
    assert!(
        graph
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.contains("unknown object")),
        "the malformed edge has a diagnostic: {:?}",
        graph.diagnostics
    );
}

#[tokio::test]
async fn wikilinks_stay_navigation_links_and_are_not_semantic_edges() {
    let system = test_system();
    let page = wiki_page(FIRST_PAGE, FIRST_TITLE).replace(
        "## Relationships\n\n_None_",
        &format!("## Relationships\n\n- [[{SECOND_PAGE}|{SECOND_TITLE}]]"),
    );
    std::fs::write(
        system
            .repository
            .join("wiki")
            .join(format!("{FIRST_PAGE}.md")),
        page,
    )
    .unwrap();
    commit_all(&system.repository, "docs(wiki): link two pages");
    knowledge_index(&system).rebuild().unwrap();

    let graph = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();
    assert_eq!(graph.nodes.len(), 1, "a wikilink adds no graph node");
    assert!(graph.edges.is_empty(), "a wikilink is not a semantic edge");
    assert_eq!(graph.navigation_links.len(), 1);
    assert_eq!(graph.navigation_links[0].to_object_id, SECOND_PAGE);
}

#[tokio::test]
async fn the_graph_after_a_rebuild_matches_the_graph_before() {
    let system = test_system();
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            FIRST_PAGE,
            SECOND_PAGE,
            "refines",
            "active",
        ),
    );
    commit_all(
        &system.repository,
        "feat(knowledge): record one relationship",
    );
    knowledge_index(&system).rebuild().unwrap();
    let before = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();
    knowledge_index(&system).rebuild().unwrap();
    let after = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();
    assert_eq!(before.nodes, after.nodes);
    assert_eq!(before.edges, after.edges);
}

#[tokio::test]
async fn the_graph_survives_the_deletion_of_the_derived_index() {
    let system = test_system();
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            FIRST_PAGE,
            SECOND_PAGE,
            "refines",
            "active",
        ),
    );
    commit_all(
        &system.repository,
        "feat(knowledge): record one relationship",
    );
    knowledge_index(&system).rebuild().unwrap();
    let before = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();

    for name in ["index.sqlite3", "index.sqlite3-wal", "index.sqlite3-shm"] {
        let path = system.config.runtime.home.join(name);
        if path.exists() {
            std::fs::remove_file(&path).unwrap();
        }
    }
    let store = RuntimeStore::open(&system.config.runtime.home).unwrap();
    let index = KnowledgeIndex::new(system.repository.clone(), store.clone());
    index.rebuild().unwrap();
    let after = build_graph(
        &store,
        &system.repository,
        &GraphRequest::new(FIRST_PAGE, Sensitivity::LocalOnly),
    )
    .unwrap();
    assert_eq!(before.nodes, after.nodes);
    assert_eq!(before.edges, after.edges);
    assert_eq!(store.list_relationships().unwrap().len(), 1);
}

#[tokio::test]
async fn the_promotion_revalidates_the_evidence_before_it_applies() {
    let system = test_system();
    let candidate_relationship_id = ingest_and_extract(&system, "supports").await;
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_relationship_promotion(CandidateRelationshipPromotionRequest {
            candidate_relationship_id,
            reason: None,
            actor: "reviewer".to_string(),
        })
        .unwrap();
    let source = system.store.list_sources().unwrap().remove(0);
    let mut manifest = source;
    manifest.candidate_relationships[0].citations[0].content_sha256 =
        "0000000000000000000000000000000000000000000000000000000000000000".to_string();
    let source_path = system
        .repository
        .join("sources")
        .join(format!("{}.md", manifest.source_id));
    std::fs::write(&source_path, llmcorpus_core::render_source_page(&manifest)).unwrap();

    let error = service
        .approve(&proposal.proposal_id, "reviewer")
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("evidence does not validate"),
        "the evidence is revalidated: {error}"
    );
    assert!(
        !system.repository.join("relationships").exists()
            || std::fs::read_dir(system.repository.join("relationships"))
                .unwrap()
                .count()
                == 0,
        "no Relationship Record is created"
    );
}

#[tokio::test]
async fn a_promoted_candidate_relationship_cannot_be_promoted_again() {
    let system = test_system();
    let candidate_relationship_id = ingest_and_extract(&system, "supports").await;
    let service = proposal_service(&system);
    let proposal = service
        .create_candidate_relationship_promotion(CandidateRelationshipPromotionRequest {
            candidate_relationship_id: candidate_relationship_id.clone(),
            reason: None,
            actor: "reviewer".to_string(),
        })
        .unwrap();
    service
        .approve(&proposal.proposal_id, "reviewer")
        .await
        .unwrap();

    let error = service
        .create_candidate_relationship_promotion(CandidateRelationshipPromotionRequest {
            candidate_relationship_id,
            reason: None,
            actor: "reviewer".to_string(),
        })
        .unwrap_err();
    assert!(
        error.to_string().contains("already promoted"),
        "a promoted candidate cannot be promoted twice: {error}"
    );
}

#[tokio::test]
async fn the_source_relationship_vocabulary_is_separate() {
    let system = test_system();
    let source_id = "src_01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let other_source_id = "src_01ARZ3NDEKTSV4RRFFQ69G5FB";
    for id in [source_id, other_source_id] {
        let content = format!(
            "---\napi_version: 1\nsource_id: {id}\noriginal_raw_id: raw_{id}\nreadable_raw_id: raw_{id}\nchunk_set_id: chunkset_01ARZ3NDEKTSV4RRFFQ69G5FAV\ntitle: Source\nlifecycle_status: active\nextraction_status: completed\nextraction_record_id: ext_01ARZ3NDEKTSV4RRFFQ69G5FAV\nsummary: A source summary.\nkey_points: []\nstructure: One paragraph.\ncandidate_assertions: []\ncandidate_relationships: []\ncandidate_classifications: []\ncreated_at: 2026-01-01T00:00:00Z\nupdated_at: 2026-01-01T00:00:00Z\n---\n\n# Source\n\n## Summary\n\nA source summary.\n\n## Key Points\n\n_None_\n\n## Structure\n\nOne paragraph.\n\n## Candidate Assertions\n\n_None_\n\n## Candidate Relationships\n\n_None_\n\n## Related Wiki Pages\n\n_None_\n"
        );
        std::fs::write(
            system.repository.join("sources").join(format!("{id}.md")),
            content,
        )
        .unwrap();
    }
    let mut record = relationship(
        "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
        source_id,
        other_source_id,
        "version_of",
        "active",
    );
    record.kind = "source".to_string();
    write_relationship(&system.repository, &record);
    commit_all(
        &system.repository,
        "feat(knowledge): record a source relationship",
    );
    knowledge_index(&system).rebuild().unwrap();

    let graph = build_graph(
        &system.store,
        &system.repository,
        &GraphRequest::new(source_id, Sensitivity::LocalOnly),
    )
    .unwrap();
    assert_eq!(graph.edges.len(), 1);
    assert_eq!(graph.edges[0].relationship_type, "version_of");
}

#[tokio::test]
async fn the_graph_reads_the_governed_relationships_of_the_index() {
    let system = test_system();
    write_relationship(
        &system.repository,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            FIRST_PAGE,
            SECOND_PAGE,
            "supports",
            "active",
        ),
    );
    commit_all(
        &system.repository,
        "feat(knowledge): record one relationship",
    );
    knowledge_index(&system).rebuild().unwrap();
    let records = system.store.list_relationships().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].from_id, FIRST_PAGE);
    let value: Value = serde_json::to_value(&records[0]).unwrap();
    assert_eq!(value["relationship_id"], "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV");
    assert_eq!(value["relationship_type"], "supports");
}

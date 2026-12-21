use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use llmcorpus_core::{
    AssertionBlock, Config, ExtractionService, HumanEditService, IngestionModelClient,
    KnowledgeIndex, MemoryStorage, ModelCompletionRequest, ModelCompletionResponse, ModelUsage,
    QueryModelClient, QueryService, QueryTool, RawBlobStorage, RawIngestionService,
    RelationshipRecord, RuntimeStore, SearchQuery, Sensitivity, StableId, WikiPageDocument,
    build_graph, initialize_repository, parse_relationship, parse_source_manifest, parse_wiki_page,
    render_relationship, render_wiki_page,
};
use proptest::prelude::*;
use serde_json::{Value, json};
use tempfile::TempDir;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    #[test]
    fn malformed_authoritative_documents_fail_without_panicking(content in ".*") {
        assert!(parse_wiki_page(&content).is_err());
        assert!(parse_source_manifest(&content).is_err());
        assert!(parse_relationship(&content).is_err());
    }
}

struct HardeningSystem {
    _workspace: TempDir,
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
}

fn hardening_system() -> HardeningSystem {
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
    HardeningSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

fn commit_all(repository: &PathBuf, message: &str) {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["add", "-A"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            message,
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
}

fn wiki_page(page_id: &str, title: &str, text: &str) -> String {
    let mut page = WikiPageDocument::new(
        page_id.to_string(),
        title,
        format!("A bounded summary about {title}."),
        Sensitivity::LocalOnly,
        "2026-12-21T00:00:00Z",
    );
    let assertion_id = StableId::generate("as_").unwrap().as_str().to_string();
    page.assertions.push(AssertionBlock {
        assertion_id,
        label: "Hardening assertion".to_string(),
        text: text.to_string(),
        candidate_id: None,
        source_id: None,
        status: "active".to_string(),
        evidence_chunk_ids: Vec::new(),
    });
    format!("{}\n\n## Disputes\n\n_None_\n", render_wiki_page(&page))
}

#[test]
fn duplicate_assertion_ids_are_rejected_by_index_rebuild() {
    let system = hardening_system();
    let page_id = "page_01ARZ3NDEKTSV4RRFFQ69G5FAV";
    let document = parse_wiki_page(&wiki_page(page_id, "Duplicate", "Evidence.")).unwrap();
    let mut duplicated = document.clone();
    duplicated.assertions[0].assertion_id = document.assertions[0].assertion_id.clone();
    duplicated.assertions.push(document.assertions[0].clone());
    std::fs::write(
        system.repository.join("wiki").join(format!("{page_id}.md")),
        render_wiki_page(&duplicated),
    )
    .unwrap();
    let index = KnowledgeIndex::new(system.repository.clone(), system.store.clone());
    let error = index.rebuild().unwrap_err();
    assert!(error.to_string().contains("duplicate Assertion ID"));
}

fn relationship(
    relationship_id: &str,
    from_id: &str,
    to_id: &str,
    relationship_type: &str,
) -> RelationshipRecord {
    RelationshipRecord {
        api_version: 1,
        relationship_id: relationship_id.to_string(),
        kind: "wiki".to_string(),
        from_id: from_id.to_string(),
        to_id: to_id.to_string(),
        relationship_type: relationship_type.to_string(),
        status: "active".to_string(),
        evidence_assertion_ids: Vec::new(),
        evidence_chunk_ids: Vec::new(),
        created_from_candidate_relationship_id: "crel_unresolved".to_string(),
        confidence: 0.8,
        source_id: "src_unresolved".to_string(),
        extraction_id: "extr_unresolved".to_string(),
        created_at: "2026-12-21T00:00:00Z".to_string(),
        updated_at: "2026-12-21T00:00:00Z".to_string(),
    }
}

fn seed_two_pages(system: &HardeningSystem) {
    for (page_id, title) in [
        ("page_01ARZ3NDEKTSV4RRFFQ69G5FAV", "First Page"),
        ("page_01ARZ3NDEKTSV4RRFFQ69G5FB", "Second Page"),
    ] {
        std::fs::write(
            system.repository.join("wiki").join(format!("{page_id}.md")),
            wiki_page(page_id, title, "Evidence."),
        )
        .unwrap();
    }
}

fn write_relationship(system: &HardeningSystem, record: &RelationshipRecord) {
    std::fs::write(
        system
            .repository
            .join("relationships")
            .join(format!("{}.yaml", record.relationship_id)),
        render_relationship(record).unwrap(),
    )
    .unwrap();
}

#[test]
fn invalid_graph_references_and_cycles_return_diagnostics_without_panicking() {
    let missing_system = hardening_system();
    seed_two_pages(&missing_system);
    write_relationship(
        &missing_system,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "page_missing",
            "related_to",
        ),
    );
    KnowledgeIndex::new(
        missing_system.repository.clone(),
        missing_system.store.clone(),
    )
    .rebuild()
    .unwrap();
    let graph = build_graph(
        &missing_system.store,
        &missing_system.repository,
        &llmcorpus_core::GraphRequest::new(
            "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            Sensitivity::LocalOnly,
        ),
    )
    .unwrap();
    assert!(graph.edges.is_empty());
    assert!(
        graph
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.contains("unknown object"))
    );

    let cycle_system = hardening_system();
    seed_two_pages(&cycle_system);
    write_relationship(
        &cycle_system,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "page_01ARZ3NDEKTSV4RRFFQ69G5FB",
            "related_to",
        ),
    );
    write_relationship(
        &cycle_system,
        &relationship(
            "rel_01ARZ3NDEKTSV4RRFFQ69G5FB",
            "page_01ARZ3NDEKTSV4RRFFQ69G5FB",
            "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
            "related_to",
        ),
    );
    KnowledgeIndex::new(cycle_system.repository.clone(), cycle_system.store.clone())
        .rebuild()
        .unwrap();
    let mut request = llmcorpus_core::GraphRequest::new(
        "page_01ARZ3NDEKTSV4RRFFQ69G5FAV",
        Sensitivity::LocalOnly,
    );
    request.depth = 8;
    let graph = build_graph(&cycle_system.store, &cycle_system.repository, &request).unwrap();
    assert_eq!(graph.nodes.len(), 2);
    assert_eq!(graph.edges.len(), 2);
    assert!(graph.diagnostics.iter().any(|item| item.contains("cycle")));
}

#[test]
fn oversized_queries_and_documents_stay_bounded() {
    let system = hardening_system();
    std::fs::write(
        system
            .repository
            .join("wiki/page_01ARZ3NDEKTSV4RRFFQ69G5FAV.md"),
        wiki_page("page_01ARZ3NDEKTSV4RRFFQ69G5FAV", "Bounded", "needle"),
    )
    .unwrap();
    KnowledgeIndex::new(system.repository.clone(), system.store.clone())
        .rebuild()
        .unwrap();
    let mut query = SearchQuery::new("needle", Sensitivity::LocalOnly);
    query.page_size = 1;
    let results = system.store.search(&query).unwrap();
    assert!(results.total > 0);
    assert_eq!(results.returned, 1);
    for group in &results.groups {
        assert!(group.hits.len() <= 1);
        for hit in &group.hits {
            assert!(hit.snippet.len() < 200);
        }
    }

    let body = "needle ".repeat(64 * 1024);
    std::fs::write(
        system
            .repository
            .join("wiki/page_01ARZ3NDEKTSV4RRFFQ69G5FAV.md"),
        wiki_page("page_01ARZ3NDEKTSV4RRFFQ69G5FAV", "Oversized", &body),
    )
    .unwrap();
    let oversized_query = SearchQuery::new("needle ".repeat(64 * 1024), Sensitivity::LocalOnly);
    let oversized_results = system.store.search(&oversized_query).unwrap();
    assert_eq!(oversized_results.total, 0);
    assert_eq!(oversized_results.returned, 0);
    let error = KnowledgeIndex::new(system.repository.clone(), system.store.clone())
        .rebuild()
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("exceeds the 16384 character limit")
    );
}

struct DeterministicModelClient {
    responses: Mutex<VecDeque<Result<String, String>>>,
    calls: Mutex<usize>,
}

impl DeterministicModelClient {
    fn new(responses: Vec<Result<String, String>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            calls: Mutex::new(0),
        }
    }
}

impl IngestionModelClient for DeterministicModelClient {
    fn complete(
        &self,
        _request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        *self.calls.lock().unwrap() += 1;
        let response = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("response queue is empty");
        let content = response.map_err(anyhow::Error::msg)?;
        Ok(ModelCompletionResponse {
            content: content.clone(),
            response_text: content,
            usage: ModelUsage {
                prompt_tokens: 1,
                completion_tokens: 1,
                total_tokens: 2,
            },
        })
    }
}

fn ingest(system: &HardeningSystem) -> Vec<Value> {
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = RawIngestionService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        storage,
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(ingestion.run_once()).unwrap();
    system
        .store
        .list_chunks()
        .unwrap()
        .into_iter()
        .map(|chunk| {
            json!({
                "chunk_set_id": chunk.chunk_set_id,
                "chunk_id": chunk.chunk_id,
                "content_sha256": chunk.content_sha256,
                "text": chunk.text
            })
        })
        .collect()
}

#[test]
fn truncated_model_json_dead_letters_without_an_authority_record() {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &workspace.path().join("runtime")).unwrap();
    let generated = std::fs::read_to_string(repository.join("llmcorpus.toml")).unwrap();
    let configuration = generated
        .replace(
            "stability_interval_seconds = 2",
            "stability_interval_seconds = 1",
        )
        .replace("max_attempts = 5", "max_attempts = 2")
        .replace("backoff_base_seconds = 2", "backoff_base_seconds = 1");
    std::fs::write(repository.join("llmcorpus.toml"), configuration).unwrap();
    commit_all(&repository, "chore(test): initialize hardening repository");
    std::fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nFirst evidence.\n",
    )
    .unwrap();
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    let system = HardeningSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    };
    let chunks = ingest(&system);
    let valid = json!({
        "title": "Example Evidence",
        "source_reference": "example.md",
        "language": "en",
        "summary": "A concise governed summary.",
        "key_points": ["A stable key point."],
        "structure": "One heading and one paragraph.",
        "candidate_assertions": [{
            "text": "The example contains evidence.",
            "confidence": 0.9,
            "classification": "claim",
            "citations": [{
                "chunk_set_id": chunks[0]["chunk_set_id"],
                "chunk_id": chunks[0]["chunk_id"],
                "content_sha256": chunks[0]["content_sha256"]
            }]
        }],
        "candidate_relationships": [],
        "candidate_classifications": []
    })
    .to_string();
    let truncated = valid[..valid.len() / 2].to_string();
    let client = Arc::new(DeterministicModelClient::new(vec![
        Ok(truncated.clone()),
        Ok(truncated),
    ]));
    let service = ExtractionService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        client.clone(),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(service.run_once()).unwrap();
    let connection =
        rusqlite::Connection::open(system.config.runtime.home.join("index.sqlite3")).unwrap();
    connection
        .execute(
            "UPDATE ingestion_tasks SET updated_at = '2020-01-01T00:00:00.000Z' WHERE task_key LIKE 'extraction:%'",
            [],
        )
        .unwrap();
    drop(connection);
    let report = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(client.calls.lock().unwrap().to_owned(), 2);
    assert_eq!(report.processed[0].state, "dead_letter");
    assert!(report.processed[0].error.as_ref().unwrap().contains("EOF"));
    assert!(system.store.list_sources().unwrap().is_empty());
}

#[tokio::test]
async fn query_tool_rejects_path_traversal_before_local_access() {
    let system = hardening_system();
    struct DisabledModel;

    #[async_trait::async_trait]
    impl QueryModelClient for DisabledModel {
        async fn complete(
            &self,
            _prompt: &str,
            _max_output_tokens: u32,
        ) -> Result<llmcorpus_core::QueryModelResponse, anyhow::Error> {
            unreachable!("path traversal must fail before model execution")
        }
    }

    let service = QueryService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        Arc::new(DisabledModel),
    )
    .unwrap();
    let result = service
        .execute_tool_for_test(QueryTool::Search, "../runtime/index.sqlite3")
        .await;
    assert_eq!(result.state, "error");
    assert_eq!(result.error.as_deref(), Some("path traversal rejected"));
}

#[tokio::test]
async fn concurrent_edit_capture_creates_one_proposal() {
    let system = hardening_system();
    let page_id = "page_01ARZ3NDEKTSV4RRFFQ69G5FAV";
    std::fs::write(
        system.repository.join("wiki").join(format!("{page_id}.md")),
        wiki_page(page_id, "Concurrent", "The original evidence."),
    )
    .unwrap();
    commit_all(&system.repository, "docs(wiki): seed concurrent edit");
    std::fs::write(
        system.repository.join("wiki").join(format!("{page_id}.md")),
        wiki_page(page_id, "Concurrent", "The changed evidence."),
    )
    .unwrap();
    let service = Arc::new(HumanEditService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
    ));
    let handles = (0..8)
        .map(|_| {
            let service = service.clone();
            std::thread::spawn(move || service.capture(None).unwrap())
        })
        .collect::<Vec<_>>();
    let reports = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect::<Vec<_>>();
    let proposal_count = reports
        .iter()
        .map(|report| report.proposals.len())
        .sum::<usize>();
    let unchanged_count = reports
        .iter()
        .map(|report| report.unchanged.len())
        .sum::<usize>();
    assert_eq!(proposal_count, 1, "reports: {reports:?}");
    assert_eq!(unchanged_count, 7, "reports: {reports:?}");
    assert!(reports.iter().all(|report| report.quarantined.is_empty()));
}

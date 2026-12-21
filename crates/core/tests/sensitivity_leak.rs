use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use llmcorpus_core::{
    AssertionBlock, Config, KnowledgeIndex, QueryModelClient, QueryRequest, QueryService,
    RuntimeStore, SearchQuery, Sensitivity, WikiPageDocument, build_graph, initialize_repository,
    render_wiki_page,
};
use tempfile::TempDir;

const SECRET: &str = "CLASSIFIED-EVIDENCE-8f21";

#[derive(Clone)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for SharedWriter {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct LeakSystem {
    _workspace: TempDir,
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
}

struct RecordingModel {
    prompts: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl QueryModelClient for RecordingModel {
    async fn complete(
        &self,
        prompt: &str,
        _max_output_tokens: u32,
    ) -> Result<llmcorpus_core::QueryModelResponse, anyhow::Error> {
        self.prompts.lock().unwrap().push(prompt.to_string());
        Ok(llmcorpus_core::QueryModelResponse {
            answer_markdown: "No governed evidence supports this answer.".to_string(),
            citation_ids: Vec::new(),
            usage: llmcorpus_core::QueryTokenUsage {
                prompt_tokens: 1,
                completion_tokens: 1,
                total_tokens: 2,
            },
        })
    }
}

fn leak_system() -> LeakSystem {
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
    LeakSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

#[tokio::test]
async fn local_only_evidence_stays_out_of_policy_outputs_and_logs() {
    let system = leak_system();
    let mut page = WikiPageDocument::new(
        "page_01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
        "Local Secret",
        "The summary is visible only at local-only policy.".to_string(),
        Sensitivity::LocalOnly,
        "2026-12-21T00:00:00Z",
    );
    page.assertions.push(AssertionBlock {
        assertion_id: "as_01ARZ3NDEKTSV4RRFFQ69G5FAV".to_string(),
        label: "Secret assertion".to_string(),
        text: format!("{SECRET} is retained under local-only policy."),
        candidate_id: None,
        source_id: None,
        status: "active".to_string(),
        evidence_chunk_ids: Vec::new(),
    });
    std::fs::write(
        system
            .repository
            .join("wiki/page_01ARZ3NDEKTSV4RRFFQ69G5FAV.md"),
        render_wiki_page(&page),
    )
    .unwrap();
    KnowledgeIndex::new(system.repository.clone(), system.store.clone())
        .rebuild()
        .unwrap();

    let public_search = system.store.search(&SearchQuery::new(
        "CLASSIFIED-EVIDENCE",
        Sensitivity::Public,
    ));
    assert!(
        public_search.unwrap().groups.is_empty(),
        "public search excludes local-only evidence"
    );
    let graph = build_graph(
        &system.store,
        &system.repository,
        &llmcorpus_core::GraphRequest::new("page_01ARZ3NDEKTSV4RRFFQ69G5FAV", Sensitivity::Public),
    )
    .unwrap();
    assert!(graph.nodes.is_empty());
    assert!(graph.edges.is_empty());

    let model = Arc::new(RecordingModel {
        prompts: Mutex::new(Vec::new()),
    });
    let service = QueryService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        model.clone(),
    )
    .unwrap();
    let logs = Arc::new(Mutex::new(Vec::new()));
    let writer_logs = SharedWriter(logs.clone());
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer_logs.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let mut request = QueryRequest::new("policy", None);
    request.max_sensitivity = Sensitivity::Public;
    let run = service.run(request).await.unwrap();
    let run_payload = serde_json::to_string(&run).unwrap();
    assert!(
        !run_payload.contains(SECRET),
        "leaked payload: {run_payload}"
    );
    let evidence_payload = serde_json::to_string(&run.evidence_bundle).unwrap();
    assert!(
        !evidence_payload.contains(SECRET),
        "leaked evidence: {evidence_payload}"
    );
    assert!(
        model
            .prompts
            .lock()
            .unwrap()
            .iter()
            .all(|prompt| !prompt.contains(SECRET))
    );
    assert!(!String::from_utf8_lossy(&logs.lock().unwrap()).contains(SECRET));
}

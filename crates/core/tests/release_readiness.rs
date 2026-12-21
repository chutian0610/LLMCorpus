use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use llmcorpus_core::{
    ApplicationResult, Config, ExtractionService, FeedbackService, GraphRequest,
    IngestionModelClient, KnowledgeIndex, MemoryStorage, ModelCompletionRequest,
    ModelCompletionResponse, ModelUsage, ProposalService, QueryModelClient, QueryRequest,
    QueryService, RawIngestionService, RuntimeStore, SearchQuery, build_graph,
    initialize_repository,
};
use serde_json::{Value, json};
use tempfile::TempDir;

struct TestSystem {
    _workspace: TempDir,
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
}

struct CountingModel {
    content: String,
    calls: Arc<Mutex<usize>>,
}

impl IngestionModelClient for CountingModel {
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
                completion_tokens: 5,
                total_tokens: 15,
            },
        })
    }
}

struct StaticQueryModel {
    content: &'static str,
}

#[async_trait::async_trait]
impl QueryModelClient for StaticQueryModel {
    async fn complete(
        &self,
        _prompt: &str,
        _max_output_tokens: u32,
    ) -> Result<llmcorpus_core::QueryModelResponse, anyhow::Error> {
        let value: Value = serde_json::from_str(self.content)?;
        Ok(serde_json::from_value(value)?)
    }
}

fn test_system() -> TestSystem {
    let _workspace = TempDir::new().unwrap();
    let repository = _workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &_workspace.path().join("runtime")).unwrap();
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
    std::process::Command::new("git")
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
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    TestSystem {
        _workspace,
        repository,
        config,
        store,
    }
}

fn commit_count(repository: &Path) -> usize {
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

fn ingest_and_extract(system: &TestSystem, model: &Arc<CountingModel>) -> Vec<String> {
    std::fs::write(
        system.repository.join("raw-inbox/example.md"),
        "# Example\n\nFirst evidence.\n\n## Details\n\nSecond evidence.\n",
    )
    .unwrap();
    let ingestion = RawIngestionService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
        Arc::new(MemoryStorage::new()),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(ingestion.run_once()).unwrap();

    let chunks = system.store.list_chunks().unwrap();
    let citation = json!({
        "chunk_set_id": chunks[0].chunk_set_id,
        "chunk_id": chunks[0].chunk_id,
        "content_sha256": chunks[0].content_sha256
    });
    let extraction_output = json!({
        "title": "Example Evidence",
        "source_reference": "example.md",
        "language": "en",
        "summary": "A concise governed summary.",
        "key_points": ["It supplies stable evidence."],
        "structure": "A top-level heading followed by details.",
        "candidate_assertions": [{
            "text": "The example contains first evidence.",
            "confidence": 0.9,
            "classification": "claim",
            "citations": [citation]
        }],
        "candidate_relationships": [],
        "candidate_classifications": ["technical-reference"]
    })
    .to_string();
    let extraction = ExtractionService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
        Arc::new(CountingModel {
            content: extraction_output,
            calls: model.calls.clone(),
        }),
    );
    runtime.block_on(extraction.run_once()).unwrap();

    system
        .store
        .list_sources()
        .unwrap()
        .into_iter()
        .flat_map(|source| source.candidate_assertions)
        .map(|candidate| candidate.candidate_id)
        .collect()
}

#[test]
fn the_full_mvp_path_survives_restart_and_rebuild() {
    let system = test_system();
    let ingestion_model = Arc::new(CountingModel {
        content: "{}".to_string(),
        calls: Arc::new(Mutex::new(0)),
    });
    let candidates = ingest_and_extract(&system, &ingestion_model);
    assert_eq!(candidates.len(), 1);
    assert_eq!(*ingestion_model.calls.lock().unwrap(), 1);

    let proposals = ProposalService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
    );
    let promotion = proposals
        .create_candidate_promotion(llmcorpus_core::CandidatePromotionRequest {
            candidate_id: candidates[0].clone(),
            target_page_id: None,
            new_page_title: Some("Example Evidence".to_string()),
            reason: Some("Promote the governed claim.".to_string()),
            actor: "local-user".to_string(),
        })
        .unwrap();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let outcome = runtime
        .block_on(proposals.approve(&promotion.proposal_id, "local-user"))
        .unwrap();
    assert_eq!(outcome.result, ApplicationResult::Applied);
    let page_id = outcome.object_id.expect("promotion returns its page");

    let commits_after_promotion = commit_count(&system.repository);
    let reopened_store = {
        drop(system.store);
        RuntimeStore::open(&system.config.runtime.home).unwrap()
    };
    KnowledgeIndex::new(&system.repository, reopened_store.clone())
        .rebuild()
        .unwrap();
    let search = reopened_store
        .search(&SearchQuery::new(
            "first evidence",
            llmcorpus_core::Sensitivity::LocalOnly,
        ))
        .unwrap();
    assert!(search.total > 0);
    let graph = build_graph(
        &reopened_store,
        &system.repository,
        &GraphRequest::new(page_id.as_str(), llmcorpus_core::Sensitivity::LocalOnly),
    )
    .unwrap();
    assert!(
        graph
            .nodes
            .iter()
            .any(|node| node.object_id == page_id.as_str())
    );

    let answer_response = r#"{"answer_markdown":"The example contains first evidence.","citation_ids":[1],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#;
    let query = QueryService::new(
        &system.repository,
        system.config.clone(),
        reopened_store.clone(),
        Arc::new(StaticQueryModel {
            content: answer_response,
        }),
    )
    .unwrap();
    let run = runtime
        .block_on(query.run(QueryRequest::new("first evidence", None)))
        .unwrap();
    assert_eq!(run.state, "answered");
    assert_eq!(run.citations.len(), 1);
    assert!(run.answer_markdown.is_some());

    let feedback_content = json!({
        "action": "correction",
        "candidate_assertion": {
            "text": "The corrected evidence is governed.",
            "classification": "claim",
            "confidence": 0.8,
            "citation_id": 1
        }
    })
    .to_string();
    let feedback_model = Arc::new(CountingModel {
        content: feedback_content,
        calls: Arc::new(Mutex::new(0)),
    });
    let feedback = FeedbackService::new(
        &system.repository,
        system.config.clone(),
        reopened_store.clone(),
        Arc::new(ProposalService::new(
            &system.repository,
            system.config.clone(),
            reopened_store.clone(),
        )),
        feedback_model,
    );
    let confirmation = runtime
        .block_on(feedback.confirm(
            &run.run_id,
            llmcorpus_core::ConfirmFeedbackRequest {
                feedback_action: "correction".to_string(),
                feedback_text: "Correct the evidence wording.".to_string(),
                actor: Some("local-user".to_string()),
            },
        ))
        .unwrap();
    assert!(confirmation.proposal.is_some());
    let interaction = reopened_store
        .get_interaction_raw(&confirmation.interaction.interaction_id)
        .unwrap()
        .expect("immutable feedback interaction persists");
    assert_eq!(interaction.feedback_action, "correction");
    let commits_after_feedback = commit_count(&system.repository);

    let ingestion = RawIngestionService::new(
        &system.repository,
        system.config.clone(),
        reopened_store.clone(),
        Arc::new(MemoryStorage::new()),
    );
    let replay_ingestion = runtime.block_on(ingestion.run_once()).unwrap();
    assert!(replay_ingestion.captured.is_empty());
    assert_eq!(*ingestion_model.calls.lock().unwrap(), 1);

    let final_store = {
        drop(reopened_store);
        RuntimeStore::open(&system.config.runtime.home).unwrap()
    };
    KnowledgeIndex::new(&system.repository, final_store.clone())
        .rebuild()
        .unwrap();
    let final_search = final_store
        .search(&SearchQuery::new(
            "first evidence",
            llmcorpus_core::Sensitivity::LocalOnly,
        ))
        .unwrap();
    assert!(final_search.total > 0);
    assert_eq!(
        final_store
            .get_source(&run.citations[0].source_id)
            .unwrap()
            .map(|source| source.source_id),
        Some(run.citations[0].source_id.clone())
    );
    assert_eq!(commits_after_feedback, commits_after_promotion + 2);
    assert_eq!(commit_count(&system.repository), commits_after_feedback);
}

use std::sync::Arc;

use axum::{
    Json,
    http::{Request, StatusCode},
};
use llmcorpus_core::{
    Config, ExtractionService, IngestionModelClient, MemoryStorage, ModelCompletionRequest,
    ModelCompletionResponse, ModelUsage, ProposalService, RawBlobStorage, RawIngestionService,
    RuntimeStore, initialize_repository,
};
use llmcorpus_server::{AUTHORIZATION_PREFIX, create_router_with_extraction};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

const PAGE_ID: &str = "page_01ARZ3NDEKTSV4RRFFQ69G5FAV";

struct TestModelClient;

impl IngestionModelClient for TestModelClient {
    fn complete(
        &self,
        _request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        Ok(ModelCompletionResponse {
            content: "{}".to_string(),
            response_text: "{}".to_string(),
            usage: ModelUsage {
                prompt_tokens: 1,
                completion_tokens: 1,
                total_tokens: 2,
            },
        })
    }
}

struct TestSystem {
    _workspace: TempDir,
    repository: std::path::PathBuf,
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
        repository.join("wiki").join(format!("{PAGE_ID}.md")),
        wiki_page("The governed summary."),
    )
    .unwrap();
    for arguments in [
        vec!["add", "-A"],
        vec![
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            "chore(test): seed the knowledge base",
        ],
    ] {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&repository)
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success());
    }
    TestSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

fn wiki_page(summary: &str) -> String {
    format!(
        "---\npage_id: {PAGE_ID}\ntitle: Example Topic\nlanguage: en\nsensitivity: local-only\nstatus: active\ncreated_at: 2026-01-01T00:00:00Z\nupdated_at: 2026-01-01T00:00:00Z\n---\n\n# Example Topic\n\n## Summary\n\n{summary}\n\n## Assertions\n\n_None_\n\n## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n\n## Sources\n\n_None_\n"
    )
}

fn router(system: &TestSystem, token: &str) -> axum::Router {
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = Arc::new(RawIngestionService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        storage,
    ));
    create_router_with_extraction(
        system.config.clone(),
        system.repository.clone(),
        token.to_string(),
        system.store.clone(),
        ingestion,
        Arc::new(ExtractionService::new(
            system.repository.clone(),
            system.config.clone(),
            system.store.clone(),
            Arc::new(TestModelClient),
        )),
        Arc::new(ProposalService::new(
            system.repository.clone(),
            system.config.clone(),
            system.store.clone(),
        )),
    )
}

#[tokio::test]
async fn the_api_shows_the_quarantined_edits_and_their_recovery_guidance() {
    let system = test_system();
    let token = "local-secret".to_string();
    let app = router(&system, &token);
    std::fs::write(
        system.repository.join("wiki").join(format!("{PAGE_ID}.md")),
        "---\npage_id: [broken\n---\n\nno frontmatter\n",
    )
    .unwrap();

    let scan = request(app.clone(), "POST", "/api/v1/edits/scan", &token, None).await;
    assert_eq!(scan.0, StatusCode::OK);
    let scan: Value = serde_json::from_slice(&scan.1).unwrap();
    assert_eq!(scan["data"]["observed"], 1);
    assert_eq!(
        scan["data"]["quarantined"].as_array().unwrap().len(),
        1,
        "the invalid edit is quarantined"
    );

    let quarantine = request(app.clone(), "GET", "/api/v1/quarantine", &token, None).await;
    assert_eq!(quarantine.0, StatusCode::OK);
    let quarantine: Value = serde_json::from_slice(&quarantine.1).unwrap();
    let records = quarantine["data"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record["file_path"], format!("wiki/{PAGE_ID}.md").as_str());
    assert!(!record["errors"].as_array().unwrap().is_empty());
    assert!(record["guidance"].as_str().unwrap().contains("restored"));
    let quarantine_id = record["quarantine_id"].as_str().unwrap();

    let entry = request(
        app.clone(),
        "GET",
        &format!("/api/v1/quarantine/{quarantine_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(entry.0, StatusCode::OK);
    let entry: Value = serde_json::from_slice(&entry.1).unwrap();
    assert_eq!(
        entry["data"]["content"].as_str().unwrap(),
        "---\npage_id: [broken\n---\n\nno frontmatter\n",
        "the quarantined content stays available for repair"
    );
}

#[tokio::test]
async fn the_api_shows_the_human_edit_proposal_state() {
    let system = test_system();
    let token = "local-secret".to_string();
    let app = router(&system, &token);
    std::fs::write(
        system.repository.join("wiki").join(format!("{PAGE_ID}.md")),
        wiki_page("The edited summary."),
    )
    .unwrap();

    let scan = request(app.clone(), "POST", "/api/v1/edits/scan", &token, None).await;
    assert_eq!(scan.0, StatusCode::OK);
    let scan: Value = serde_json::from_slice(&scan.1).unwrap();
    let proposals = scan["data"]["proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 1);
    let proposal_id = proposals[0]["proposal_id"].as_str().unwrap();

    let listed = request(
        app.clone(),
        "GET",
        "/api/v1/proposals?kind=human_edit",
        &token,
        None,
    )
    .await;
    assert_eq!(listed.0, StatusCode::OK);
    let listed: Value = serde_json::from_slice(&listed.1).unwrap();
    let records = listed["data"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["proposal_id"], proposal_id);
    assert_eq!(records[0]["status"], "proposed");
    assert_eq!(records[0]["target"]["object_id"], PAGE_ID);
    assert!(
        records[0]["before"]
            .as_str()
            .unwrap()
            .contains("The governed summary.")
    );
    assert!(
        records[0]["after"]
            .as_str()
            .unwrap()
            .contains("The edited summary.")
    );
    assert!(
        records[0]["validation"]
            .as_str()
            .unwrap()
            .contains("passed")
    );

    let approved = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{proposal_id}/approve"),
        &token,
        Some(Json(json!({ "actor": "reviewer" }))),
    )
    .await;
    assert_eq!(approved.0, StatusCode::OK);
    let approved: Value = serde_json::from_slice(&approved.1).unwrap();
    assert_eq!(approved["data"]["result"], "applied");
    assert_eq!(approved["data"]["object_id"], PAGE_ID);
}

async fn request(
    app: axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Json<Value>>,
) -> (StatusCode, axum::body::Bytes) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"));
    let request = match body {
        Some(Json(value)) => request
            .header("content-type", "application/json")
            .body(value.to_string())
            .unwrap(),
        None => request.body(String::new()).unwrap(),
    };
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, bytes)
}

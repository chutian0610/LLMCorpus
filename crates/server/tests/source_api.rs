use std::sync::{Arc, Mutex};

use axum::{
    Json,
    http::{Request, StatusCode},
};
use llmcorpus_core::{
    Config, ExtractionService, IngestionModelClient, MemoryStorage, ModelCompletionRequest,
    ModelCompletionResponse, ModelUsage, RawBlobStorage, RawIngestionService, RuntimeStore,
    initialize_repository,
};
use llmcorpus_server::{AUTHORIZATION_PREFIX, create_router_with_extraction};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

struct TestModelClient {
    response: Mutex<Option<String>>,
    calls: Mutex<usize>,
}

impl TestModelClient {
    fn new(response: String) -> Self {
        Self {
            response: Mutex::new(Some(response)),
            calls: Mutex::new(0),
        }
    }
}

impl IngestionModelClient for TestModelClient {
    fn complete(
        &self,
        _request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        *self.calls.lock().unwrap() += 1;
        let Some(content) = self.response.lock().unwrap().take() else {
            anyhow::bail!("model already consumed");
        };
        Ok(ModelCompletionResponse {
            content: content.clone(),
            response_text: content,
            usage: ModelUsage {
                prompt_tokens: 10,
                completion_tokens: 20,
                total_tokens: 30,
            },
        })
    }
}

#[tokio::test]
async fn source_and_extraction_records_are_inspectable() {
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
    std::process::Command::new("git")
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
    let token = "{{SECRET_jkr8f2wi}}".to_string();
    std::fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nFirst evidence.\n",
    )
    .unwrap();
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = Arc::new(RawIngestionService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        storage,
    ));
    let app = create_router_with_extraction(
        config.clone(),
        token.clone(),
        store.clone(),
        ingestion,
        Arc::new(ExtractionService::new(
            repository.clone(),
            config.clone(),
            store.clone(),
            Arc::new(TestModelClient::new(
                json!({
                    "title": "Example Evidence",
                    "source_reference": "example.md",
                    "language": "en",
                    "summary": "Governed summary.",
                    "key_points": ["A stable key point."],
                    "structure": "One heading and one paragraph.",
                    "candidate_assertions": [],
                    "candidate_relationships": [],
                    "candidate_classifications": ["technical-reference"]
                })
                .to_string(),
            )),
        )),
    );

    let scan = request(app.clone(), "POST", "/api/v1/raw-inbox/scan", &token, None).await;
    assert_eq!(scan.0, StatusCode::OK);
    let chunks = request(app.clone(), "GET", "/api/v1/chunks", &token, None).await;
    assert_eq!(chunks.0, StatusCode::OK);
    let chunks: Value = serde_json::from_slice(&chunks.1).unwrap();
    let chunk = chunks["data"].as_array().unwrap()[0].clone();

    let extraction = request(app.clone(), "POST", "/api/v1/extraction/run", &token, None).await;
    assert_eq!(extraction.0, StatusCode::OK);
    let report: Value = serde_json::from_slice(&extraction.1).unwrap();
    assert_eq!(report["data"]["processed"][0]["state"], "completed");

    let sources = request(app.clone(), "GET", "/api/v1/sources", &token, None).await;
    assert_eq!(sources.0, StatusCode::OK);
    let sources: Value = serde_json::from_slice(&sources.1).unwrap();
    let source = sources["data"].as_array().unwrap()[0].clone();
    let source_id = source["source_id"].as_str().unwrap().to_string();
    assert_eq!(source["extraction_status"], "completed");

    let detail = request(
        app.clone(),
        "GET",
        &format!("/api/v1/sources/{source_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(detail.0, StatusCode::OK);
    let detail: Value = serde_json::from_slice(&detail.1).unwrap();
    assert_eq!(detail["data"]["source"]["summary"], "Governed summary.");
    assert_eq!(
        detail["data"]["extraction_record"]["prompt_template_id"],
        "source-extraction-v1"
    );
    assert_eq!(
        detail["data"]["extraction_record"]["input_chunks"][0]["chunk_id"],
        chunk["chunk_id"]
    );

    let records = request(
        app.clone(),
        "GET",
        "/api/v1/extraction-records",
        &token,
        None,
    )
    .await;
    assert_eq!(records.0, StatusCode::OK);
    let records: Value = serde_json::from_slice(&records.1).unwrap();
    assert_eq!(records["data"].as_array().unwrap().len(), 1);
}

type RequestResponse = (StatusCode, axum::body::Bytes);

async fn request(
    app: axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Json<Value>>,
) -> RequestResponse {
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

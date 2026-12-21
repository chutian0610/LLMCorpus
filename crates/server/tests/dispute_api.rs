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

struct TestModelClient;

impl IngestionModelClient for TestModelClient {
    fn complete(
        &self,
        request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        let chunk_set_id = request
            .user_prompt
            .split("chunk_set_id=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .ok_or_else(|| anyhow::anyhow!("prompt is missing a chunk_set_id reference"))?;
        let chunk_id = request
            .user_prompt
            .split("chunk_id=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .ok_or_else(|| anyhow::anyhow!("prompt is missing a chunk_id reference"))?;
        let content_sha256 = request
            .user_prompt
            .split("content_sha256=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .ok_or_else(|| anyhow::anyhow!("prompt is missing a content_sha256 reference"))?;
        let citation = |chunk_id: &str| {
            json!({
                "chunk_set_id": chunk_set_id,
                "chunk_id": chunk_id,
                "content_sha256": content_sha256
            })
        };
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
                "citations": [citation(chunk_id)]
            }, {
                "text": "The example contains second evidence.",
                "confidence": 0.7,
                "classification": "claim",
                "citations": [citation(chunk_id)]
            }],
            "candidate_relationships": [],
            "candidate_classifications": []
        })
        .to_string();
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
    for arguments in [
        vec!["add", ".gitignore", "llmcorpus.toml"],
        vec![
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            "chore(test): initialize repository",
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

async fn json_response(response: RequestResponse) -> Value {
    serde_json::from_slice(&response.1).unwrap()
}

async fn prepare(system: &TestSystem, token: &str) -> (axum::Router, String, String, Value) {
    let app = router(system, token);
    let response = request(app.clone(), "POST", "/api/v1/raw-inbox/scan", token, None).await;
    assert_eq!(response.0, StatusCode::OK);
    let response = request(app.clone(), "POST", "/api/v1/extraction/run", token, None).await;
    assert_eq!(response.0, StatusCode::OK);
    let response = request(app.clone(), "GET", "/api/v1/sources", token, None).await;
    let payload = json_response(response).await;
    let candidates = payload["data"][0]["candidate_assertions"]
        .as_array()
        .unwrap()
        .clone();
    let mut page_id = None;
    let mut assertion_ids = Vec::new();
    for candidate in candidates {
        let candidate_id = candidate["candidate_id"].as_str().unwrap().to_string();
        let target_page_id = page_id.clone();
        let new_page_title = page_id.is_none().then_some("Example Evidence");
        let response = request(
            app.clone(),
            "POST",
            "/api/v1/proposals",
            token,
            Some(Json(json!({
                "kind": "candidate_assertion_promotion",
                "candidate_id": candidate_id,
                "target_page_id": target_page_id,
                "new_page_title": new_page_title,
                "actor": "local-user"
            }))),
        )
        .await;
        assert_eq!(response.0, StatusCode::CREATED);
        let proposal = json_response(response).await;
        let proposal_id = proposal["data"]["proposal_id"]
            .as_str()
            .unwrap()
            .to_string();
        let response = request(
            app.clone(),
            "POST",
            &format!("/api/v1/proposals/{proposal_id}/approve"),
            token,
            Some(Json(json!({"actor": "local-user"}))),
        )
        .await;
        assert_eq!(response.0, StatusCode::OK);
        let applied = json_response(response).await;
        if page_id.is_none() {
            page_id = Some(applied["data"]["object_id"].as_str().unwrap().to_string());
        }
        assertion_ids.push(
            applied["data"]["assertion_id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let citation = system
        .store
        .get_assertion(&assertion_ids[0])
        .unwrap()
        .unwrap()
        .citations
        .remove(0);
    let citation = json!({
        "chunk_set_id": citation.chunk_set_id,
        "chunk_id": citation.chunk_id,
        "content_sha256": citation.content_sha256
    });
    (app, page_id.unwrap(), assertion_ids.remove(0), citation)
}

fn assertion_status(page: &str, assertion_id: &str) -> String {
    let marker = format!("^{assertion_id}");
    let position = page.find(&marker).unwrap();
    page[..position]
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("- status: "))
        .unwrap()
        .to_string()
}

#[tokio::test]
async fn disputes_can_be_created_resolved_and_read_through_the_api() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (app, page_id, side_a, side_b, citation) = {
        let (app, page_id, first, citation) = prepare(&system, &token).await;
        let response = request(app.clone(), "GET", "/api/v1/assertions", &token, None).await;
        let payload = json_response(response).await;
        let side_b = payload["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|assertion| assertion["assertion_id"].as_str().unwrap().to_string())
            .find(|assertion_id| assertion_id != &first)
            .unwrap();
        (app, page_id, first, side_b, citation)
    };
    let response = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(json!({
            "kind": "dispute_creation",
            "dispute_creation": {
                "title": "Conflicting example claims",
                "side_a_assertion_id": side_a,
                "side_b_assertion_id": side_b,
                "temporal_scope": "2025 through 2026",
                "citations": [citation],
                "reason": "Preserve the disagreement.",
                "actor": "local-user"
            }
        }))),
    )
    .await;
    assert_eq!(response.0, StatusCode::CREATED);
    let proposal = json_response(response).await;
    let proposal_id = proposal["data"]["proposal_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(proposal["data"]["kind"], "dispute_creation");

    let response = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{proposal_id}/approve"),
        &token,
        Some(Json(json!({"actor": "local-user"}))),
    )
    .await;
    assert_eq!(response.0, StatusCode::OK);
    let dispute_id = json_response(response).await["data"]["object_id"]
        .as_str()
        .unwrap()
        .to_string();
    let response = request(app.clone(), "GET", "/api/v1/disputes", &token, None).await;
    assert_eq!(response.0, StatusCode::OK);
    let disputes = json_response(response).await;
    assert_eq!(disputes["data"].as_array().unwrap().len(), 1);
    assert_eq!(disputes["data"][0]["dispute_id"], dispute_id.as_str());
    assert_eq!(disputes["data"][0]["status"], "open");

    let response = request(
        app.clone(),
        "GET",
        &format!("/api/v1/disputes/{dispute_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(response.0, StatusCode::OK);
    let detail = json_response(response).await;
    assert_eq!(detail["data"]["side_a"]["assertion_id"], side_a.as_str());
    assert_eq!(detail["data"]["side_b"]["assertion_id"], side_b.as_str());
    assert_eq!(detail["data"]["temporal_scope"], "2025 through 2026");

    let response = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(json!({
            "kind": "dispute_resolution",
            "dispute_resolution": {
                "dispute_id": dispute_id,
                "target_status": "resolved",
                "outcome": "for",
                "selected_assertion_id": side_a,
                "temporal_scope": null,
                "synthesis": null,
                "reason": "Side A survives review.",
                "actor": "local-user"
            }
        }))),
    )
    .await;
    eprintln!(
        "resolution response={}",
        String::from_utf8_lossy(&response.1)
    );
    assert_eq!(response.0, StatusCode::CREATED);
    let resolution = json_response(response).await;
    let resolution_id = resolution["data"]["proposal_id"]
        .as_str()
        .unwrap()
        .to_string();
    let response = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{resolution_id}/approve"),
        &token,
        Some(Json(json!({"actor": "local-user"}))),
    )
    .await;
    assert_eq!(response.0, StatusCode::OK);

    let response = request(
        app.clone(),
        "GET",
        "/api/v1/disputes?status=resolved",
        &token,
        None,
    )
    .await;
    let disputes = json_response(response).await;
    assert_eq!(disputes["data"][0]["status"], "resolved");
    assert_eq!(disputes["data"][0]["resolution"], "resolved_for");
    assert_eq!(
        disputes["data"][0]["selected_assertion_id"],
        side_a.as_str()
    );
    let page =
        std::fs::read_to_string(system.repository.join("wiki").join(format!("{page_id}.md")))
            .unwrap();
    assert_eq!(assertion_status(&page, &side_a), "active");
    assert_eq!(assertion_status(&page, &side_b), "deprecated");
}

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
        let content = json!({
            "title": "Example Evidence",
            "source_reference": "example.md",
            "language": "en",
            "summary": "Governed summary.",
            "key_points": ["A stable key point."],
            "structure": "One heading and one paragraph.",
            "candidate_assertions": [{
                "text": "First evidence is present.",
                "confidence": 0.8,
                "classification": "claim",
                "citations": [{
                    "chunk_set_id": chunk_set_id,
                    "chunk_id": chunk_id,
                    "content_sha256": content_sha256
                }]
            }],
            "candidate_relationships": [],
            "candidate_classifications": ["technical-reference"]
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
        "# Example\n\nFirst evidence.\n",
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

async fn prepare(system: &TestSystem, token: &str) -> (axum::Router, String) {
    let app = router(system, token);
    let scan = request(app.clone(), "POST", "/api/v1/raw-inbox/scan", token, None).await;
    assert_eq!(scan.0, StatusCode::OK);
    let extraction = request(app.clone(), "POST", "/api/v1/extraction/run", token, None).await;
    assert_eq!(extraction.0, StatusCode::OK);
    let sources = request(app.clone(), "GET", "/api/v1/sources", token, None).await;
    let sources: Value = serde_json::from_slice(&sources.1).unwrap();
    let source = sources["data"].as_array().unwrap()[0].clone();
    let candidate_id = source["candidate_assertions"][0]["candidate_id"]
        .as_str()
        .unwrap()
        .to_string();
    (app, candidate_id)
}

#[tokio::test]
async fn a_reviewer_can_approve_a_proposal_and_promote_one_candidate() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (app, candidate_id) = prepare(&system, &token).await;

    let created = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(json!({
            "kind": "candidate_assertion_promotion",
            "candidate_id": candidate_id,
            "new_page_title": "Example Evidence",
            "reason": "Promote the governed claim."
        }))),
    )
    .await;
    assert_eq!(created.0, StatusCode::CREATED);
    let created: Value = serde_json::from_slice(&created.1).unwrap();
    let proposal_id = created["data"]["proposal_id"].as_str().unwrap().to_string();
    assert_eq!(created["data"]["status"], "proposed");
    assert_eq!(created["data"]["kind"], "candidate_assertion_promotion");
    assert_eq!(created["data"]["candidate_id"], candidate_id.as_str());
    assert!(!created["data"]["reason"].as_str().unwrap().is_empty());
    assert!(!created["data"]["evidence"].as_str().unwrap().is_empty());
    assert!(!created["data"]["before"].as_str().unwrap().is_empty());
    assert!(!created["data"]["after"].as_str().unwrap().is_empty());
    assert_eq!(created["data"]["affected_ids"].as_array().unwrap().len(), 2);

    let listed = request(
        app.clone(),
        "GET",
        "/api/v1/proposals?status=proposed&kind=candidate_assertion_promotion",
        &token,
        None,
    )
    .await;
    assert_eq!(listed.0, StatusCode::OK);
    let listed: Value = serde_json::from_slice(&listed.1).unwrap();
    assert_eq!(listed["data"].as_array().unwrap().len(), 1);

    let detail = request(
        app.clone(),
        "GET",
        &format!("/api/v1/proposals/{proposal_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(detail.0, StatusCode::OK);
    let detail: Value = serde_json::from_slice(&detail.1).unwrap();
    assert_eq!(detail["data"]["proposal_id"], proposal_id.as_str());
    assert_eq!(detail["data"]["validation_result"], "passed");

    let approved = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{proposal_id}/approve"),
        &token,
        Some(Json(json!({"actor": "local-user"}))),
    )
    .await;
    assert_eq!(approved.0, StatusCode::OK);
    let approved: Value = serde_json::from_slice(&approved.1).unwrap();
    assert_eq!(approved["data"]["result"], "applied");
    assert_eq!(approved["data"]["status"], "applied");
    assert!(approved["data"]["commit"].as_str().is_some());

    let assertions = request(app.clone(), "GET", "/api/v1/assertions", &token, None).await;
    assert_eq!(assertions.0, StatusCode::OK);
    let assertions: Value = serde_json::from_slice(&assertions.1).unwrap();
    assert_eq!(assertions["data"].as_array().unwrap().len(), 1);
    assert_eq!(assertions["data"][0]["candidate_id"], candidate_id.as_str());

    let page_id = approved["data"]["object_id"].as_str().unwrap();
    let page =
        std::fs::read_to_string(system.repository.join("wiki").join(format!("{page_id}.md")))
            .unwrap();
    assert_eq!(page.matches("^as_").count(), 1, "page: {page}");

    let applied = request(
        app.clone(),
        "GET",
        "/api/v1/proposals?status=applied",
        &token,
        None,
    )
    .await;
    let applied: Value = serde_json::from_slice(&applied.1).unwrap();
    assert_eq!(applied["data"].as_array().unwrap().len(), 1);
    assert!(applied["data"][0]["application_commit"].as_str().is_some());
    assert_eq!(applied["data"][0]["author"], "local-user");
    assert!(applied["data"][0]["risk"].as_str().is_some());
    assert_eq!(applied["data"][0]["approver"], "local-user");
    assert!(
        applied["data"][0]["applied_commit_subject"]
            .as_str()
            .unwrap()
            .contains("promote")
    );
}

#[tokio::test]
async fn a_proposal_lists_the_controlled_status_vocabulary() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (app, _) = prepare(&system, &token).await;
    for status in [
        "drafted", "proposed", "approved", "applied", "rejected", "failed", "obsolete",
    ] {
        let listed = request(
            app.clone(),
            "GET",
            &format!("/api/v1/proposals?status={status}"),
            &token,
            None,
        )
        .await;
        assert_eq!(listed.0, StatusCode::OK, "status filter: {status}");
    }
}

#[tokio::test]
async fn a_reviewer_can_reject_a_proposal_and_keep_the_candidate_inspectable() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (app, candidate_id) = prepare(&system, &token).await;
    let created = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(json!({
            "kind": "candidate_assertion_promotion",
            "candidate_id": candidate_id,
            "new_page_title": "Example Evidence"
        }))),
    )
    .await;
    let created: Value = serde_json::from_slice(&created.1).unwrap();
    let proposal_id = created["data"]["proposal_id"].as_str().unwrap().to_string();

    let rejected = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{proposal_id}/reject"),
        &token,
        Some(Json(json!({"actor": "local-user", "reason": "not yet"}))),
    )
    .await;
    assert_eq!(rejected.0, StatusCode::OK);
    let rejected: Value = serde_json::from_slice(&rejected.1).unwrap();
    assert_eq!(rejected["data"]["result"], "rejected");
    assert_eq!(rejected["data"]["status"], "rejected");

    let detail = request(
        app.clone(),
        "GET",
        &format!("/api/v1/proposals/{proposal_id}"),
        &token,
        None,
    )
    .await;
    let detail: Value = serde_json::from_slice(&detail.1).unwrap();
    assert_eq!(detail["data"]["status"], "rejected");
    assert_eq!(detail["data"]["candidate_id"], candidate_id.as_str());

    let assertions = request(app.clone(), "GET", "/api/v1/assertions", &token, None).await;
    let assertions: Value = serde_json::from_slice(&assertions.1).unwrap();
    assert!(assertions["data"].as_array().unwrap().is_empty());

    let sources = request(app.clone(), "GET", "/api/v1/sources", &token, None).await;
    let sources: Value = serde_json::from_slice(&sources.1).unwrap();
    assert_eq!(
        sources["data"][0]["candidate_assertions"][0]["candidate_id"],
        candidate_id.as_str()
    );
}

#[tokio::test]
async fn approving_a_proposal_with_invalid_evidence_is_refused() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (app, candidate_id) = prepare(&system, &token).await;
    let created = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(json!({
            "kind": "candidate_assertion_promotion",
            "candidate_id": candidate_id,
            "new_page_title": "Example Evidence"
        }))),
    )
    .await;
    let created: Value = serde_json::from_slice(&created.1).unwrap();
    let proposal_id = created["data"]["proposal_id"].as_str().unwrap().to_string();
    let chunk = system.store.list_chunks().unwrap().remove(0);
    let connection =
        rusqlite::Connection::open(system.config.runtime.home.join("index.sqlite3")).unwrap();
    connection
        .execute(
            "UPDATE chunks SET text = 'tampered evidence' WHERE chunk_id = ?1",
            [&chunk.chunk_id],
        )
        .unwrap();

    let approved = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{proposal_id}/approve"),
        &token,
        Some(Json(json!({"actor": "local-user"}))),
    )
    .await;
    assert_eq!(approved.0, StatusCode::UNPROCESSABLE_ENTITY);
    let approved: Value = serde_json::from_slice(&approved.1).unwrap();
    assert_eq!(approved["error"]["code"], "VALIDATION_FAILED");
    assert!(!approved["error"]["details"].as_array().unwrap().is_empty());

    let assertions = request(app.clone(), "GET", "/api/v1/assertions", &token, None).await;
    let assertions: Value = serde_json::from_slice(&assertions.1).unwrap();
    assert!(assertions["data"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn approving_an_unknown_proposal_reports_not_found() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (app, _) = prepare(&system, &token).await;
    let approved = request(
        app.clone(),
        "POST",
        "/api/v1/proposals/proposal_01EXAMPLEULID0000000000/approve",
        &token,
        Some(Json(json!({"actor": "local-user"}))),
    )
    .await;
    assert_eq!(approved.0, StatusCode::NOT_FOUND);
    let approved: Value = serde_json::from_slice(&approved.1).unwrap();
    assert_eq!(approved["error"]["code"], "PROPOSAL_NOT_FOUND");
}

#[tokio::test]
async fn an_unknown_proposal_filter_is_rejected() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (app, _) = prepare(&system, &token).await;
    let listed = request(
        app.clone(),
        "GET",
        "/api/v1/proposals?status=nope",
        &token,
        None,
    )
    .await;
    assert_eq!(listed.0, StatusCode::BAD_REQUEST);
    let listed: Value = serde_json::from_slice(&listed.1).unwrap();
    assert_eq!(listed["error"]["code"], "INVALID_PROPOSAL_FILTER");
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

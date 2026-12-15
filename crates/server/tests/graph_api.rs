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

const FIRST_PAGE: &str = "page_01ARZ3NDEKTSV4RRFFQ69G5FAV";
const SECOND_PAGE: &str = "page_01ARZ3NDEKTSV4RRFFQ69G5FB";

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
            "candidate_assertions": [],
            "candidate_relationships": [{
                "from_page_title": "Example Evidence",
                "to_page_title": "Related Topic",
                "relation_type": "supports",
                "confidence": 0.7,
                "citations": [{
                    "chunk_set_id": chunk_set_id,
                    "chunk_id": chunk_id,
                    "content_sha256": content_sha256
                }]
            }],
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

fn wiki_page(page_id: &str, title: &str) -> String {
    format!(
        "---\npage_id: {page_id}\ntitle: {title}\nlanguage: en\nsensitivity: local-only\nstatus: active\ncreated_at: 2026-01-01T00:00:00Z\nupdated_at: 2026-01-01T00:00:00Z\n---\n\n# {title}\n\n## Summary\n\nThe governed summary.\n\n## Assertions\n\n_None_\n\n## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n\n## Sources\n\n_None_\n"
    )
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
        wiki_page(FIRST_PAGE, "Example Evidence"),
    )
    .unwrap();
    std::fs::write(
        repository.join("wiki").join(format!("{SECOND_PAGE}.md")),
        wiki_page(SECOND_PAGE, "Related Topic"),
    )
    .unwrap();
    std::fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nFirst evidence.\n",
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
async fn the_api_lists_the_candidate_relationships_and_promotes_one() {
    let system = test_system();
    let token = "local-secret".to_string();
    let app = router(&system, &token);
    let scan = request(app.clone(), "POST", "/api/v1/raw-inbox/scan", &token, None).await;
    assert_eq!(scan.0, StatusCode::OK);
    let extraction = request(app.clone(), "POST", "/api/v1/extraction/run", &token, None).await;
    assert_eq!(extraction.0, StatusCode::OK);

    let listed = request(
        app.clone(),
        "GET",
        "/api/v1/candidate-relationships",
        &token,
        None,
    )
    .await;
    assert_eq!(listed.0, StatusCode::OK);
    let listed: Value = serde_json::from_slice(&listed.1).unwrap();
    let candidates = listed["data"].as_array().unwrap();
    assert_eq!(candidates.len(), 1);
    let candidate = &candidates[0];
    assert_eq!(candidate["relation_type"], "supports");
    assert_eq!(candidate["from_page_id"], FIRST_PAGE);
    assert_eq!(candidate["to_page_id"], SECOND_PAGE);
    assert_eq!(candidate["lifecycle_status"], "new");
    assert!(candidate["source_id"].as_str().is_some());
    assert!(candidate["extraction_record_id"].as_str().is_some());
    assert_eq!(candidate["citations"].as_array().unwrap().len(), 1);

    let created = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(json!({
            "kind": "candidate_relationship_promotion",
            "candidate_relationship_id": candidate["candidate_relationship_id"]
        }))),
    )
    .await;
    assert_eq!(created.0, StatusCode::CREATED);
    let created: Value = serde_json::from_slice(&created.1).unwrap();
    let proposal_id = created["data"]["proposal_id"].as_str().unwrap();
    assert_eq!(created["data"]["kind"], "candidate_relationship_promotion");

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
    let relationship_id = approved["data"]["object_id"].as_str().unwrap();

    let relationships = request(app.clone(), "GET", "/api/v1/relationships", &token, None).await;
    assert_eq!(relationships.0, StatusCode::OK);
    let relationships: Value = serde_json::from_slice(&relationships.1).unwrap();
    let records = relationships["data"].as_array().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0]["relationship_id"], relationship_id);
    assert_eq!(records[0]["relationship_type"], "supports");
    assert_eq!(records[0]["status"], "active");
}

#[tokio::test]
async fn the_graph_api_returns_the_bounded_governed_graph() {
    let system = test_system();
    let token = "local-secret".to_string();
    let app = router(&system, &token);
    let scan = request(app.clone(), "POST", "/api/v1/raw-inbox/scan", &token, None).await;
    assert_eq!(scan.0, StatusCode::OK);
    let extraction = request(app.clone(), "POST", "/api/v1/extraction/run", &token, None).await;
    assert_eq!(extraction.0, StatusCode::OK);
    let candidates = request(
        app.clone(),
        "GET",
        "/api/v1/candidate-relationships",
        &token,
        None,
    )
    .await;
    let candidates: Value = serde_json::from_slice(&candidates.1).unwrap();
    let candidate_id = candidates["data"][0]["candidate_relationship_id"]
        .as_str()
        .unwrap();
    let created = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(json!({
            "kind": "candidate_relationship_promotion",
            "candidate_relationship_id": candidate_id
        }))),
    )
    .await;
    let created: Value = serde_json::from_slice(&created.1).unwrap();
    let proposal_id = created["data"]["proposal_id"].as_str().unwrap();
    let approved = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{proposal_id}/approve"),
        &token,
        Some(Json(json!({ "actor": "reviewer" }))),
    )
    .await;
    assert_eq!(approved.0, StatusCode::OK);

    let rebuild = request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
    assert_eq!(rebuild.0, StatusCode::OK);

    let graph = request(
        app.clone(),
        "GET",
        &format!("/api/v1/graph?root={FIRST_PAGE}"),
        &token,
        None,
    )
    .await;
    assert_eq!(graph.0, StatusCode::OK);
    let graph: Value = serde_json::from_slice(&graph.1).unwrap();
    assert_eq!(graph["data"]["root"], FIRST_PAGE);
    assert_eq!(graph["data"]["depth"], 1);
    assert_eq!(graph["data"]["node_limit"], 300);
    assert_eq!(graph["data"]["capped"], false);
    assert_eq!(graph["data"]["nodes"].as_array().unwrap().len(), 2);
    let edges = graph["data"]["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 1);
    assert_eq!(edges[0]["relationship_type"], "supports");
    assert_eq!(edges[0]["status"], "active");
    assert!(edges[0]["relationship_id"].as_str().is_some());
}

#[tokio::test]
async fn the_graph_api_needs_a_root() {
    let system = test_system();
    let token = "local-secret".to_string();
    let app = router(&system, &token);
    let graph = request(app.clone(), "GET", "/api/v1/graph", &token, None).await;
    assert_eq!(graph.0, StatusCode::BAD_REQUEST);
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

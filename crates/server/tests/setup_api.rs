use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    http::{Request, StatusCode},
};
use llmcorpus_server::assets::FrontendAssets;
use llmcorpus_server::setup::{Binder, BoundKnowledgeBase, SetupState, create_setup_router};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

const SETUP_TOKEN: &str = "setup-token";
const BOUND_TOKEN: &str = "bound-token";

fn setup_router(state_root: &Path, bound: Arc<Mutex<Vec<PathBuf>>>) -> Router {
    let daemon_state = state_root.join("daemon");
    std::fs::create_dir_all(&daemon_state).expect("the daemon state directory is created");
    let runtime_root = state_root.join("runtimes");
    let binder_root = runtime_root.clone();
    let binder: Binder = Arc::new(move |path: PathBuf| {
        bound
            .lock()
            .expect("the binder is not poisoned")
            .push(path.clone());
        Ok(BoundKnowledgeBase {
            path: path.clone(),
            runtime_home: binder_root.join("knowledge"),
            token: BOUND_TOKEN.to_string(),
        })
    });
    create_setup_router(SetupState {
        token: SETUP_TOKEN.to_string(),
        daemon_state,
        runtime_root,
        frontend: FrontendAssets::resolve(),
        port: 7430,
        binder,
    })
}

fn request(method: &str, uri: &str, token: Option<&str>, body: Option<Value>) -> Request<String> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:7430");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    match body {
        Some(value) => builder
            .header("content-type", "application/json")
            .body(value.to_string())
            .expect("the request is valid"),
        None => builder.body(String::new()).expect("the request is valid"),
    }
}

async fn call(app: Router, request: Request<String>) -> (StatusCode, Value) {
    let response = app
        .oneshot(request)
        .await
        .expect("the response is returned");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the body is read");
    let payload = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, payload)
}

#[tokio::test]
async fn setup_status_reports_the_unbound_daemon() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);

    let (status, payload) = call(app, request("GET", "/api/v1/setup/status", None, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(payload["data"]["bound"], json!(false));
}

#[tokio::test]
async fn setup_session_returns_the_setup_token() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);

    let (status, payload) = call(app, request("GET", "/api/v1/setup/session", None, None)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(payload["data"]["token"], json!(SETUP_TOKEN));
}

#[tokio::test]
async fn setup_refuses_a_foreign_host() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);

    let request = Request::builder()
        .method("GET")
        .uri("/api/v1/setup/status")
        .header("host", "evil.example.com")
        .body(String::new())
        .expect("the request is valid");
    let (status, _) = call(app, request).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn setup_refuses_a_foreign_origin() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);

    let request = Request::builder()
        .method("POST")
        .uri("/api/v1/setup/knowledge-bases")
        .header("origin", "http://evil.example.com")
        .header("content-type", "application/json")
        .body(json!({"action": "create", "path": "/tmp/knowledge"}).to_string())
        .expect("the request is valid");
    let (status, _) = call(app, request).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn creating_a_knowledge_base_requires_the_setup_token() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);
    let path = workspace.path().join("knowledge");

    let (status, _) = call(
        app,
        request(
            "POST",
            "/api/v1/setup/knowledge-bases",
            None,
            Some(json!({"action": "create", "path": path.to_string_lossy()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn creating_a_knowledge_base_binds_it() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound.clone());
    let path = workspace.path().join("knowledge");

    let (status, payload) = call(
        app,
        request(
            "POST",
            "/api/v1/setup/knowledge-bases",
            Some(SETUP_TOKEN),
            Some(json!({"action": "create", "path": path.to_string_lossy()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(payload["data"]["token"], json!(BOUND_TOKEN));
    assert!(path.join("llmcorpus.toml").is_file());
    assert!(path.join("wiki").is_dir());
    assert!(path.join(".git").is_dir());
    assert_eq!(bound.lock().unwrap().as_slice(), &[path]);
    let binding = std::fs::read_to_string(workspace.path().join("daemon/binding.json"))
        .expect("the binding pointer is written");
    assert!(binding.contains("knowledge"));
}

#[tokio::test]
async fn creating_a_knowledge_base_refuses_a_relative_path() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);

    let (status, _) = call(
        app,
        request(
            "POST",
            "/api/v1/setup/knowledge-bases",
            Some(SETUP_TOKEN),
            Some(json!({"action": "create", "path": "relative/knowledge"})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn creating_a_knowledge_base_refuses_an_initialized_one() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);
    let path = workspace.path().join("knowledge");
    std::fs::create_dir_all(&path).expect("the directory is created");
    std::fs::write(path.join("llmcorpus.toml"), "schema_version = 1\n")
        .expect("the configuration is written");

    let (status, _) = call(
        app,
        request(
            "POST",
            "/api/v1/setup/knowledge-bases",
            Some(SETUP_TOKEN),
            Some(json!({"action": "create", "path": path.to_string_lossy()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn opening_refuses_a_path_without_a_knowledge_base() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);
    let path = workspace.path().join("empty");
    std::fs::create_dir_all(&path).expect("the directory is created");

    let (status, _) = call(
        app,
        request(
            "POST",
            "/api/v1/setup/knowledge-bases",
            Some(SETUP_TOKEN),
            Some(json!({"action": "open", "path": path.to_string_lossy()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn inspection_reports_the_repository_state() {
    let workspace = TempDir::new().expect("the workspace is created");
    let bound = Arc::new(Mutex::new(Vec::new()));
    let app = setup_router(workspace.path(), bound);
    let path = workspace.path().join("knowledge");
    std::fs::create_dir_all(&path).expect("the directory is created");

    let (status, payload) = call(
        app,
        request(
            "GET",
            &format!("/api/v1/setup/inspect?path={}", path.to_string_lossy()),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(payload["data"]["exists"], json!(true));
    assert_eq!(payload["data"]["initialized"], json!(false));
    assert_eq!(payload["data"]["writable"], json!(true));
}

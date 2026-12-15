use axum::http::{Request, StatusCode};
use llmcorpus_core::{Config, RuntimeStore, initialize_repository};
use llmcorpus_server::{AUTHORIZATION_PREFIX, create_router};
use tempfile::TempDir;
use tower::ServiceExt;

struct TestSystem {
    _workspace: TempDir,
    config: Config,
    token: String,
    store: RuntimeStore,
}

fn test_system() -> TestSystem {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    let runtime = workspace.path().join("runtime");
    initialize_repository(&repository, &runtime).unwrap();
    let config = Config::load(&repository).unwrap();
    let token = "integration-token".to_string();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    TestSystem {
        _workspace: workspace,
        config,
        token,
        store,
    }
}

#[tokio::test]
async fn health_is_public_and_status_requires_bearer() {
    let system = test_system();
    let app = create_router(
        system.config.clone(),
        system.token.clone(),
        system.store.clone(),
    );

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/status")
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/status")
                .header("authorization", "Bearer wrong-token")
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn authenticated_status_and_embedded_frontend_are_served() {
    let system = test_system();
    let app = create_router(
        system.config.clone(),
        system.token.clone(),
        system.store.clone(),
    );

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/status")
                .header(
                    "authorization",
                    format!("{AUTHORIZATION_PREFIX}{}", system.token),
                )
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["data"]["schema_version"], 1);
    assert_eq!(payload["data"]["daemon_id"], "default");
    assert_eq!(payload["data"]["repository"], "ready");
    assert_eq!(payload["data"]["task_queue"], "not_initialized");

    let response = app
        .oneshot(Request::builder().uri("/").body(String::new()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&body).contains("LLMCorpus"));
}

#[tokio::test]
async fn openapi_schema_is_authenticated_and_served() {
    let system = test_system();
    let app = create_router(system.config.clone(), system.token, system.store.clone());
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/openapi.json")
                .header(
                    "authorization",
                    format!("{AUTHORIZATION_PREFIX}integration-token"),
                )
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[test]
fn cli_initializes_reports_status_and_doctor() {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    let runtime = workspace.path().join("runtime");
    let binary = assert_cmd::cargo::cargo_bin("llmcorpus");

    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    let output = std::process::Command::new(&binary)
        .args(["init", "--path"])
        .arg(&repository)
        .arg("--runtime-home")
        .arg(&runtime)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");

    let repeated = std::process::Command::new(&binary)
        .args(["init", "--path"])
        .arg(&repository)
        .arg("--runtime-home")
        .arg(&runtime)
        .output()
        .unwrap();
    assert!(!repeated.status.success());
    assert!(repository.join("llmcorpus.toml").is_file());

    let portable_repository = workspace.path().join("portable-knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&portable_repository)
        .output()
        .unwrap();
    let portable = std::process::Command::new(&binary)
        .args(["init", "--path"])
        .arg(&portable_repository)
        .env("HOME", workspace.path())
        .output()
        .unwrap();
    assert!(portable.status.success(), "{portable:?}");
    let status = std::process::Command::new(&binary)
        .args(["status", "--path"])
        .arg(&portable_repository)
        .arg("--json")
        .output()
        .unwrap();
    assert!(status.status.success(), "{status:?}");

    for command in [["status"], ["doctor"]] {
        let mut process = std::process::Command::new(&binary);
        process
            .args(command)
            .arg("--path")
            .arg(&repository)
            .arg("--json");
        let output = process.output().unwrap();
        assert!(output.status.success(), "{command:?} {output:?}");
    }
}

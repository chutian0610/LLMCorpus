use std::{fs, sync::Arc};

use axum::http::{Request, StatusCode};
use llmcorpus_core::{
    Config, MemoryStorage, RawBlobStorage, RawIngestionService, RuntimeStore, initialize_repository,
};
use llmcorpus_server::{AUTHORIZATION_PREFIX, create_router};
use tempfile::TempDir;
use tower::ServiceExt;

#[tokio::test]
async fn raw_lifecycle_and_sync_routes_return_controlled_statuses() {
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
    let token = "integration-token";
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = Arc::new(RawIngestionService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        storage,
    ));
    let app = create_router(config, repository.clone(), token, store.clone(), ingestion);
    fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nbody\n",
    )
    .unwrap();

    let scan = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/raw-inbox/scan")
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(scan.status(), StatusCode::OK);
    let raw_id = store.list_raws().unwrap()[0].raw_id.clone();

    let archive = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/raws/{raw_id}/lifecycle"))
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .header("content-type", "application/json")
                .body(r#"{"action":"set","target_status":"archived"}"#.to_string())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(archive.status(), StatusCode::OK);

    let restore = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/raws/{raw_id}/lifecycle"))
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .header("content-type", "application/json")
                .body(r#"{"action":"restore","target_status":"active"}"#.to_string())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(restore.status(), StatusCode::ACCEPTED);

    let missing = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/raws/raw_01EXAMPLEULID0000000000/lifecycle")
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .header("content-type", "application/json")
                .body(r#"{"action":"set","target_status":"archived"}"#.to_string())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    let run = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/sync/run")
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(run.status(), StatusCode::OK);
    let body = axum::body::to_bytes(run.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["data"]["state"], "disabled");

    let status = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/sync/status")
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(status.status(), StatusCode::OK);
}

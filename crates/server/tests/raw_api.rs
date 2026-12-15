use std::{fs, sync::Arc};

use axum::http::{Request, StatusCode};
use llmcorpus_core::{
    Config, MemoryStorage, RawBlobStorage, RawIngestionService, RuntimeStore, initialize_repository,
};
use llmcorpus_server::{AUTHORIZATION_PREFIX, create_router};
use tempfile::TempDir;
use tower::ServiceExt;

#[tokio::test]
async fn scan_exposes_raw_and_task_progress() {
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
    let token = "integration-token".to_string();
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = Arc::new(RawIngestionService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        storage,
    ));
    let app = create_router(
        config.clone(),
        repository.clone(),
        token.clone(),
        store.clone(),
        ingestion,
    );
    fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nRaw content.\n",
    )
    .unwrap();

    let response = app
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
    assert_eq!(response.status(), StatusCode::OK);
    let scan_body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let scan_payload: serde_json::Value = serde_json::from_slice(&scan_body).unwrap();
    assert_eq!(
        scan_payload["data"]["captured"].as_array().unwrap().len(),
        1
    );
    assert_eq!(scan_payload["data"]["invalid"].as_array().unwrap().len(), 0);
    assert_eq!(
        scan_payload["data"]["unstable"].as_array().unwrap().len(),
        0
    );

    for uri in ["/api/v1/raws", "/api/v1/tasks"] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri(uri)
                    .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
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
        assert_eq!(payload["data"].as_array().unwrap().len(), 1);
        if uri == "/api/v1/raws" {
            assert_eq!(payload["data"][0]["lifecycle"], "active");
            assert_eq!(payload["data"][0]["deduplication_state"], "canonical");
            assert_eq!(payload["data"][0]["origin"]["type"], "obsidian_clip");
            assert_eq!(
                payload["data"][0]["origin"]["local_relative_path"],
                "raw-inbox/example.md"
            );
        } else {
            assert_eq!(payload["data"][0]["state"], "completed");
            assert_eq!(payload["data"][0]["attempt_count"], 1);
            assert!(
                payload["data"][0]["updated_at"]
                    .as_str()
                    .unwrap()
                    .ends_with('Z')
            );
        }
    }

    let raws = store.list_raws().unwrap();
    let response = app
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/raws/{}", raws[0].raw_id))
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .body(String::new())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

use std::{fs, sync::Arc};

use axum::{
    Json,
    http::{Request, StatusCode},
};
use llmcorpus_core::{
    CitationReference, Config, MemoryStorage, RawBlobStorage, RawIngestionService, RuntimeStore,
    initialize_repository,
};
use llmcorpus_server::{AUTHORIZATION_PREFIX, create_router};
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt;

#[tokio::test]
async fn chunks_are_inspectable_and_citation_errors_are_explicit() {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &workspace.path().join("runtime")).unwrap();
    let generated = fs::read_to_string(repository.join("llmcorpus.toml")).unwrap();
    fs::write(
        repository.join("llmcorpus.toml"),
        generated.replace(
            "stability_interval_seconds = 2",
            "stability_interval_seconds = 1",
        ),
    )
    .unwrap();
    fs::write(
        repository.join(".gitignore"),
        "/.DS_Store\n/raw-inbox/\n/runtime/\n",
    )
    .unwrap();
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    let token = "{{SECRET_v4mkbxjn}}".to_string();
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = Arc::new(RawIngestionService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        storage,
    ));
    let app = create_router(config, &repository, token.clone(), store.clone(), ingestion);
    fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nFirst evidence.\n\n## Details\n\nSecond evidence.\n",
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

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/chunks")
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
    let payload: Value = serde_json::from_slice(&body).unwrap();
    let chunks = payload["data"].as_array().unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0]["original_raw_id"], chunks[0]["readable_raw_id"]);
    assert_eq!(chunks[0]["heading_path"][0], "Example");
    assert_eq!(chunks[0]["text"], "First evidence.");

    let chunk_id = chunks[0]["chunk_id"].as_str().unwrap().to_string();
    let set_id = chunks[0]["chunk_set_id"].as_str().unwrap().to_string();
    let hash = chunks[0]["content_sha256"].as_str().unwrap().to_string();

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/chunks/{chunk_id}"))
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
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
                .uri(format!("/api/v1/chunk-sets/{set_id}"))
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
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["data"]["chunk_count"], 2);

    let reference = CitationReference {
        chunk_set_id: set_id.clone(),
        chunk_id: chunk_id.clone(),
        content_sha256: hash,
    };
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/citations/validate")
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .header("content-type", "application/json")
                .body(Json(json!([reference])).to_string())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let invalid = CitationReference {
        content_sha256: "0".repeat(64),
        ..reference
    };
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/citations/validate")
                .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"))
                .header("content-type", "application/json")
                .body(Json(json!([invalid])).to_string())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let payload: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(payload["error"]["code"], "CITATION_INVALID");
    assert!(
        payload["error"]["message"]
            .as_str()
            .unwrap()
            .contains("hash mismatch")
    );
}

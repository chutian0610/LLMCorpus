use axum::http::Uri;
use llmcorpus_server::assets::FrontendAssets;
use tempfile::TempDir;

async fn body(response: axum::response::Response) -> (axum::http::StatusCode, String, String) {
    let status = response.status();
    let content_type = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("the body is read");
    (
        status,
        content_type,
        String::from_utf8_lossy(&bytes).to_string(),
    )
}

fn bundle() -> TempDir {
    let workspace = TempDir::new().expect("the workspace is created");
    let dist = workspace.path().join("dist");
    std::fs::create_dir_all(dist.join("assets")).expect("the bundle directory is created");
    std::fs::write(
        dist.join("index.html"),
        "<!doctype html><html><body><div id=\"root\"></div></body></html>",
    )
    .expect("the shell is written");
    std::fs::write(dist.join("assets/app.js"), "console.log('bundle');")
        .expect("the script is written");
    workspace
}

#[tokio::test]
async fn serves_the_application_shell() {
    let workspace = bundle();
    let assets = FrontendAssets::at(workspace.path().join("dist"));

    let (status, content_type, body) = body(assets.serve(&Uri::from_static("/")).await).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(content_type.starts_with("text/html"));
    assert!(body.contains("id=\"root\""));
}

#[tokio::test]
async fn serves_a_bundled_asset() {
    let workspace = bundle();
    let assets = FrontendAssets::at(workspace.path().join("dist"));

    let (status, content_type, body) =
        body(assets.serve(&Uri::from_static("/assets/app.js")).await).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(content_type.starts_with("text/javascript"));
    assert!(body.contains("console.log"));
}

#[tokio::test]
async fn unknown_paths_fall_back_to_the_application_shell() {
    let workspace = bundle();
    let assets = FrontendAssets::at(workspace.path().join("dist"));

    let (status, _, body) = body(assets.serve(&Uri::from_static("/areas/page-1")).await).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(body.contains("id=\"root\""));
}

#[tokio::test]
async fn refuses_a_path_traversal() {
    let workspace = bundle();
    let assets = FrontendAssets::at(workspace.path().join("dist"));

    let (status, _, _) = body(assets.serve(&Uri::from_static("/../secret")).await).await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn explains_a_missing_bundle_instead_of_failing() {
    let assets = FrontendAssets::default();
    assert!(!assets.is_available());

    let (status, content_type, body) = body(assets.serve(&Uri::from_static("/")).await).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(content_type.starts_with("text/html"));
    assert!(body.contains("LLMCorpus"));
    assert!(body.contains("package.sh"));
}

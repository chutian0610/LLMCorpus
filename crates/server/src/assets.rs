//! The frontend bundle that the daemon serves from disk.
//!
//! The bundle is a build output, not source. It is assembled next to the
//! executable by `scripts/package.sh` and is never committed to the repository.

use std::path::{Path, PathBuf};

use axum::{
    http::{StatusCode, Uri, header},
    response::{IntoResponse, Response},
};

/// The environment variable that overrides the bundle location.
pub const FRONTEND_DIR_ENV: &str = "LLMCORPUS_FRONTEND_DIR";

/// The directory that holds the bundle inside an installation.
pub const FRONTEND_DIR_NAME: &str = "frontend";

/// The page that explains a missing bundle.
const MISSING_BUNDLE_PAGE: &str = r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>LLMCorpus</title>
    <style>
      body { font-family: ui-sans-serif, system-ui, sans-serif; margin: 0; background: #08111a; color: #e7f3ff; }
      main { max-width: 760px; margin: auto; padding: 48px 24px; }
      code { background: #0e1d29; padding: 2px 6px; border-radius: 6px; }
      li { margin: 6px 0; }
    </style>
  </head>
  <body>
    <main>
      <h1>LLMCorpus</h1>
      <p>The frontend bundle is not installed next to this executable.</p>
      <p>The daemon and its API keep working. Build and install the bundle with:</p>
      <ul>
        <li><code>npm ci --prefix frontend</code> and <code>npm run build --prefix frontend</code></li>
        <li><code>bash scripts/package.sh</code> to assemble the release artifact</li>
      </ul>
      <p>
        Point the daemon at an existing bundle with the
        <code>LLMCORPUS_FRONTEND_DIR</code> environment variable, or create a knowledge
        base from the command line with <code>llmcorpus init</code>.
      </p>
    </main>
  </body>
</html>
"#;

/// The frontend bundle that the daemon serves.
#[derive(Clone, Debug, Default)]
pub struct FrontendAssets {
    root: Option<PathBuf>,
}

impl FrontendAssets {
    /// Resolves the bundle from the environment, the executable, or the working directory.
    pub fn resolve() -> Self {
        Self {
            root: resolve_root().filter(|root| root.join("index.html").is_file()),
        }
    }

    /// Uses an explicit bundle directory.
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            root: Some(root.into()),
        }
    }

    /// The bundle directory, if the bundle is available.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// Whether the bundle is available.
    pub fn is_available(&self) -> bool {
        self.root.is_some()
    }

    /// Serves one asset of the bundle, falling back to the application shell.
    pub async fn serve(&self, uri: &Uri) -> Response {
        let Some(root) = &self.root else {
            return (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
                MISSING_BUNDLE_PAGE,
            )
                .into_response();
        };
        let requested = uri.path().trim_start_matches('/');
        let requested = if requested.is_empty() {
            "index.html"
        } else {
            requested
        };
        if requested.split('/').any(|segment| segment == "..") {
            return (StatusCode::NOT_FOUND, "Not found").into_response();
        }
        let candidate = root.join(requested);
        let file = if candidate.is_file() {
            candidate
        } else {
            root.join("index.html")
        };
        let Ok(bytes) = tokio::fs::read(&file).await else {
            return (StatusCode::NOT_FOUND, "Not found").into_response();
        };
        let content_type = content_type(&file);
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, content_type)],
            bytes,
        )
            .into_response()
    }
}

fn resolve_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(value) = std::env::var(FRONTEND_DIR_ENV) {
        let value = value.trim();
        if !value.is_empty() {
            candidates.push(PathBuf::from(value));
        }
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        candidates.push(directory.join(FRONTEND_DIR_NAME).join("dist"));
        if let Some(repository) = directory.parent().and_then(Path::parent) {
            candidates.push(repository.join(FRONTEND_DIR_NAME).join("dist"));
        }
    }
    if let Ok(working_directory) = std::env::current_dir() {
        candidates.push(working_directory.join(FRONTEND_DIR_NAME).join("dist"));
    }
    candidates
        .into_iter()
        .find(|candidate| candidate.join("index.html").is_file())
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|value| value.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

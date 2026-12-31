//! The setup API that an unbound daemon serves.
//!
//! The setup API exists only while the daemon is unbound. It creates or opens a
//! Knowledge Base and then asks the daemon to bind it in process.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use llmcorpus_core::{
    Config, ConfigError, DEFAULT_MODEL_ENDPOINT, create_knowledge_base, default_runtime_home_in,
    expand_home, inspect_repository, validate_model_endpoint, write_binding_in,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{assets::FrontendAssets, envelope, error_response};

/// The Knowledge Base a setup request bound.
#[derive(Debug, Clone)]
pub struct BoundKnowledgeBase {
    pub path: PathBuf,
    pub runtime_home: PathBuf,
    pub token: String,
}

/// Binds a Knowledge Base to the running daemon.
pub type Binder = Arc<dyn Fn(PathBuf) -> anyhow::Result<BoundKnowledgeBase> + Send + Sync>;

#[derive(Clone)]
pub struct SetupState {
    pub token: String,
    pub daemon_state: PathBuf,
    pub runtime_root: PathBuf,
    pub frontend: FrontendAssets,
    pub port: u16,
    pub binder: Binder,
}

#[derive(Debug, Deserialize)]
pub struct InspectionParameters {
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct SetupKnowledgeBaseRequest {
    pub action: String,
    pub path: String,
    pub model_endpoint: Option<String>,
    pub runtime_home: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct SetupOutcome {
    pub path: String,
    pub runtime_home: String,
    pub token: String,
}

/// Builds the router that an unbound daemon serves.
pub fn create_setup_router(state: SetupState) -> Router {
    Router::new()
        .route("/healthz", get(health))
        .route("/api/v1/setup/status", get(status))
        .route("/api/v1/setup/inspect", get(inspect))
        .route("/api/v1/setup/session", get(session))
        .route("/api/v1/setup/knowledge-bases", post(knowledge_bases))
        .fallback(static_asset)
        .layer(middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state)
}

async fn static_asset(State(state): State<SetupState>, uri: axum::http::Uri) -> Response {
    state.frontend.serve(&uri).await
}

async fn health() -> &'static str {
    "ok"
}

async fn status(State(state): State<SetupState>) -> Response {
    envelope(
        json!({
            "data": {
                "bound": false,
                "daemon_state": state.daemon_state.to_string_lossy(),
                "default_model_endpoint": DEFAULT_MODEL_ENDPOINT,
            },
            "error": Value::Null
        }),
        StatusCode::OK,
    )
}

async fn inspect(
    State(_state): State<SetupState>,
    Query(parameters): Query<InspectionParameters>,
) -> Response {
    let path = match resolve_path(&parameters.path) {
        Ok(path) => path,
        Err(message) => {
            return error_response("INVALID_PATH", &message, StatusCode::BAD_REQUEST);
        }
    };
    let inspection = inspect_repository(&path);
    envelope(
        json!({
            "data": {
                "path": inspection.path.to_string_lossy(),
                "exists": inspection.exists,
                "initialized": inspection.initialized,
                "inside_git_work_tree": inspection.inside_git_work_tree,
                "writable": inspection.writable,
            },
            "error": Value::Null
        }),
        StatusCode::OK,
    )
}

async fn session(State(state): State<SetupState>) -> Response {
    envelope(
        json!({ "data": { "token": state.token }, "error": Value::Null }),
        StatusCode::OK,
    )
}

async fn knowledge_bases(
    State(state): State<SetupState>,
    Json(request): Json<SetupKnowledgeBaseRequest>,
) -> Response {
    let action = request.action.trim().to_ascii_lowercase();
    let path = match resolve_path(&request.path) {
        Ok(path) => path,
        Err(message) => {
            return error_response("INVALID_PATH", &message, StatusCode::BAD_REQUEST);
        }
    };
    match action.as_str() {
        "create" => create_knowledge_base_request(&state, &path, &request),
        "open" => open_knowledge_base_request(&state, &path),
        _ => error_response(
            "INVALID_SETUP_ACTION",
            "the setup action must be create or open",
            StatusCode::BAD_REQUEST,
        ),
    }
}

fn create_knowledge_base_request(
    state: &SetupState,
    path: &Path,
    request: &SetupKnowledgeBaseRequest,
) -> Response {
    let inspection = inspect_repository(path);
    if inspection.initialized {
        return error_response(
            "ALREADY_INITIALIZED",
            "the Knowledge Base is already initialized",
            StatusCode::CONFLICT,
        );
    }
    if !inspection.writable {
        return error_response(
            "PATH_NOT_WRITABLE",
            "the Knowledge Base path is not writable",
            StatusCode::CONFLICT,
        );
    }
    let endpoint = request
        .model_endpoint
        .as_deref()
        .map(str::trim)
        .filter(|endpoint| !endpoint.is_empty())
        .unwrap_or(DEFAULT_MODEL_ENDPOINT);
    if let Err(error) = validate_model_endpoint(endpoint) {
        return error_response(
            "INVALID_MODEL_ENDPOINT",
            &error.to_string(),
            StatusCode::BAD_REQUEST,
        );
    }
    let runtime_home = match request.runtime_home.as_deref() {
        Some(home) if !home.trim().is_empty() => match expand_home(Path::new(home.trim())) {
            Ok(home) => home,
            Err(error) => {
                return error_response(
                    "INVALID_RUNTIME_HOME",
                    &error.to_string(),
                    StatusCode::BAD_REQUEST,
                );
            }
        },
        _ => default_runtime_home_in(&state.runtime_root, path),
    };
    if let Err(error) = create_knowledge_base(path, &runtime_home, Some(endpoint)) {
        return config_error_response("SETUP_FAILED", &error);
    }
    bind(state, path)
}

fn open_knowledge_base_request(state: &SetupState, path: &Path) -> Response {
    let inspection = inspect_repository(path);
    if !inspection.initialized {
        return error_response(
            "KNOWLEDGE_BASE_NOT_INITIALIZED",
            "the path does not hold an initialized Knowledge Base",
            StatusCode::CONFLICT,
        );
    }
    if let Err(error) = Config::load(path) {
        return config_error_response("SETUP_FAILED", &error);
    }
    bind(state, path)
}

fn bind(state: &SetupState, path: &Path) -> Response {
    if let Err(error) = write_binding_in(&state.daemon_state, path) {
        return config_error_response("SETUP_FAILED", &error);
    }
    match (state.binder)(path.to_path_buf()) {
        Ok(bound) => envelope(
            json!({
                "data": SetupOutcome {
                    path: bound.path.to_string_lossy().to_string(),
                    runtime_home: bound.runtime_home.to_string_lossy().to_string(),
                    token: bound.token,
                },
                "error": Value::Null
            }),
            StatusCode::CREATED,
        ),
        Err(error) => error_response(
            "SETUP_FAILED",
            &format!("{error:#}"),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

fn resolve_path(raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("the Knowledge Base path is empty".to_string());
    }
    let expanded = expand_home(Path::new(trimmed)).map_err(|error| error.to_string())?;
    if !expanded.is_absolute() {
        return Err("the Knowledge Base path must be absolute".to_string());
    }
    Ok(expanded)
}

fn config_error_response(code: &str, error: &ConfigError) -> Response {
    let status = match error {
        ConfigError::AlreadyInitialized { .. } => StatusCode::CONFLICT,
        ConfigError::Invalid(_) => StatusCode::BAD_REQUEST,
        ConfigError::IncompatibleSchema { .. } => StatusCode::CONFLICT,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    error_response(code, &error.to_string(), status)
}

/// Refuses requests that another website could have caused.
async fn guard(
    State(state): State<SetupState>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let headers = request.headers().clone();
    if !host_is_local(&headers, state.port) {
        return error_response(
            "INVALID_HOST",
            "the setup API only answers the loopback interface",
            StatusCode::FORBIDDEN,
        );
    }
    if request.method() == Method::POST {
        if !origin_is_local(&headers, state.port) {
            return error_response(
                "INVALID_ORIGIN",
                "the setup API only answers same-origin requests",
                StatusCode::FORBIDDEN,
            );
        }
        if !bearer_matches(&headers, &state.token) {
            return error_response(
                "UNAUTHORIZED",
                "a valid bearer token is required",
                StatusCode::UNAUTHORIZED,
            );
        }
        let content_type = headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default();
        if !content_type.starts_with("application/json") {
            return error_response(
                "UNSUPPORTED_MEDIA_TYPE",
                "the setup API accepts application/json",
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
            );
        }
    }
    next.run(request).await
}

fn host_is_local(headers: &HeaderMap, port: u16) -> bool {
    headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| authority_is_local(value, port))
}

fn bearer_matches(headers: &HeaderMap, token: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix(crate::AUTHORIZATION_PREFIX))
        .is_some_and(|provided| crate::constant_time_eq(provided.as_bytes(), token.as_bytes()))
}

fn origin_is_local(headers: &HeaderMap, port: u16) -> bool {
    match headers.get(header::ORIGIN) {
        Some(value) => value
            .to_str()
            .ok()
            .and_then(|value| value.strip_prefix("http://"))
            .is_some_and(|authority| authority_is_local(authority, port)),
        None => true,
    }
}

fn authority_is_local(authority: &str, port: u16) -> bool {
    let authority = authority.trim();
    let (host, parsed_port): (String, Option<u16>) = if let Some(rest) = authority.strip_prefix('[')
    {
        match rest.split_once(']') {
            Some((host, tail)) => (
                host.to_string(),
                tail.strip_prefix(':').and_then(|value| value.parse().ok()),
            ),
            None => return false,
        }
    } else {
        match authority.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), port.parse().ok()),
            None => (authority.to_string(), None),
        }
    };
    let local = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1");
    local && parsed_port.is_none_or(|value| value == port)
}

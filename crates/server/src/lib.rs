use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use std::{path::PathBuf, sync::Arc};

use llmcorpus_core::{
    Config, ExtractionService, OpenAiCompatibleModelClient, RawIngestionService, RuntimeStore,
};
use serde::Serialize;
use serde_json::{Value, json};

pub const AUTHORIZATION_PREFIX: &str = "Bearer ";
pub const OPENAPI_SCHEMA: &str = include_str!("../assets/openapi.json");

pub const FRONTEND_ASSETS: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../frontend/dist");

#[derive(Clone)]
pub struct AppState {
    config: Config,
    token: String,
    store: RuntimeStore,
    ingestion: Arc<RawIngestionService>,
    extraction: Arc<ExtractionService>,
}

#[derive(Debug, Serialize)]
pub struct SystemStatus {
    pub schema_version: i32,
    pub daemon_id: String,
    pub runtime_home: String,
    pub index_ready: bool,
    pub repository: String,
    pub task_queue: String,
    pub git_sync: String,
    pub webdav: String,
    pub model: ModelStatus,
    pub api: String,
}

#[derive(Debug, Serialize)]
pub struct ModelStatus {
    pub endpoint: String,
    pub reachability: String,
}

pub fn create_router(
    config: Config,
    repository: impl Into<PathBuf>,
    token: impl Into<String>,
    store: RuntimeStore,
    ingestion: Arc<RawIngestionService>,
) -> Router {
    let extraction = Arc::new(ExtractionService::new(
        repository.into(),
        config.clone(),
        store.clone(),
        Arc::new(OpenAiCompatibleModelClient::new(
            config.model.endpoint.clone(),
        )),
    ));
    create_router_with_extraction(config, token, store, ingestion, extraction)
}

pub fn create_router_with_extraction(
    config: Config,
    token: impl Into<String>,
    store: RuntimeStore,
    ingestion: Arc<RawIngestionService>,
    extraction: Arc<ExtractionService>,
) -> Router {
    let state = AppState {
        config,
        token: token.into(),
        store,
        ingestion,
        extraction,
    };
    Router::new()
        .route("/healthz", get(health))
        .route("/api/v1/status", get(status))
        .route("/api/v1/raw-inbox/scan", post(scan))
        .route("/api/v1/raws", get(raws))
        .route("/api/v1/raws/{raw_id}", get(raw))
        .route("/api/v1/chunks", get(chunks))
        .route("/api/v1/chunks/{chunk_id}", get(chunk))
        .route("/api/v1/chunk-sets/{chunk_set_id}", get(chunk_set))
        .route("/api/v1/citations/validate", post(validate_citations))
        .route("/api/v1/tasks", get(tasks))
        .route("/api/v1/sources", get(sources))
        .route("/api/v1/sources/{source_id}", get(source))
        .route("/api/v1/extraction/run", post(run_extraction))
        .route("/api/v1/extraction-records", get(extraction_records))
        .route(
            "/api/v1/extraction-records/{extraction_id}",
            get(extraction_record),
        )
        .route("/api/v1/openapi.json", get(openapi))
        .fallback(static_asset)
        .with_state(state)
}

async fn chunks(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.list_chunks() {
        Ok(chunks) => envelope(
            json!({ "data": chunks, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "CHUNKS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn chunk(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(chunk_id): Path<String>,
) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.get_chunk(&chunk_id) {
        Ok(Some(chunk)) => envelope(
            json!({ "data": chunk, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "CHUNK_NOT_FOUND",
            "Chunk does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "CHUNK_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn chunk_set(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(chunk_set_id): Path<String>,
) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.get_chunk_set(&chunk_set_id) {
        Ok(Some(chunk_set)) => envelope(
            json!({ "data": chunk_set, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "CHUNK_SET_NOT_FOUND",
            "Chunk Set does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "CHUNK_SET_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn validate_citations(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(references): Json<Vec<llmcorpus_core::CitationReference>>,
) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.validate_citations(&references) {
        Ok(()) => envelope(
            json!({ "data": {"valid": true, "count": references.len()}, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "CITATION_INVALID",
            &error.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    }
}

async fn health() -> &'static str {
    "ok"
}

async fn scan(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.ingestion.run_once().await {
        Ok(report) => envelope(
            json!({ "data": report, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "INGESTION_FAILED",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn raws(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.list_raws() {
        Ok(raws) => envelope(
            json!({ "data": raws, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "RAWS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn raw(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(raw_id): Path<String>,
) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.get_raw(&raw_id) {
        Ok(Some(raw)) => envelope(json!({ "data": raw, "error": Value::Null }), StatusCode::OK),
        Ok(None) => error_response("RAW_NOT_FOUND", "Raw does not exist", StatusCode::NOT_FOUND),
        Err(error) => error_response(
            "RAW_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn tasks(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.list_tasks() {
        Ok(tasks) => envelope(
            json!({ "data": tasks, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "TASKS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn sources(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.list_sources() {
        Ok(sources) => envelope(
            json!({ "data": sources, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "SOURCES_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn source(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(source_id): Path<String>,
) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    let result = state.store.get_source(&source_id).and_then(|source| {
        let Some(source) = source else {
            return Ok(None);
        };
        let record = state
            .store
            .get_extraction_record(&source.extraction_record_id)?;
        Ok(Some((source, record)))
    });
    match result {
        Ok(Some((source, record))) => envelope(
            json!({ "data": {"source": source, "extraction_record": record}, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "SOURCE_NOT_FOUND",
            "Source does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "SOURCE_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn run_extraction(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.extraction.run_once().await {
        Ok(report) => envelope(
            json!({ "data": report, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "EXTRACTION_FAILED",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn extraction_records(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.list_extraction_records() {
        Ok(records) => envelope(
            json!({ "data": records, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "EXTRACTION_RECORDS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn extraction_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(extraction_id): Path<String>,
) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match state.store.get_extraction_record(&extraction_id) {
        Ok(Some(record)) => envelope(
            json!({ "data": record, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "EXTRACTION_RECORD_NOT_FOUND",
            "Extraction Record does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "EXTRACTION_RECORD_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn status(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    match system_status(&state.config, &state.store) {
        Ok(status) => envelope(
            json!({ "data": status, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "STATUS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

pub fn system_status(
    config: &Config,
    store: &RuntimeStore,
) -> Result<SystemStatus, llmcorpus_core::ConfigError> {
    let schema_version = store.schema_version()?;
    Ok(SystemStatus {
        schema_version,
        daemon_id: config.runtime.daemon_id.clone(),
        runtime_home: config.runtime.home.to_string_lossy().into_owned(),
        index_ready: schema_version == llmcorpus_core::runtime::RUNTIME_SCHEMA_VERSION,
        repository: "ready".to_string(),
        task_queue: if store.list_tasks()?.is_empty() {
            "ready"
        } else {
            "active"
        }
        .to_string(),
        git_sync: if config.git_sync.enabled {
            "enabled"
        } else {
            "disabled"
        }
        .to_string(),
        webdav: if config.webdav.enabled {
            "configured"
        } else {
            "disabled"
        }
        .to_string(),
        model: ModelStatus {
            endpoint: config.model.endpoint.clone(),
            reachability: "not_verified".to_string(),
        },
        api: "ready".to_string(),
    })
}

async fn openapi(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if authorize(&state, &headers).is_err() {
        return unauthorized();
    }
    envelope(
        serde_json::from_str(OPENAPI_SCHEMA).unwrap_or(Value::Null),
        StatusCode::OK,
    )
}

fn authorize(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    if state.token.is_empty() {
        return Err(unauthorized());
    }
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix(AUTHORIZATION_PREFIX));
    if provided.is_some_and(|token| constant_time_eq(token.as_bytes(), state.token.as_bytes())) {
        Ok(())
    } else {
        Err(unauthorized())
    }
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0u8, |accumulator, (left, right)| {
            accumulator | (left ^ right)
        })
        == 0
}

fn unauthorized() -> Response {
    error_response(
        "UNAUTHORIZED",
        "A valid bearer token is required",
        StatusCode::UNAUTHORIZED,
    )
}

fn error_response(code: &str, message: &str, status: StatusCode) -> Response {
    let payload = json!({
        "data": Value::Null,
        "error": {"code": code, "message": message, "details": []}
    });
    envelope(payload, status)
}

fn envelope(payload: Value, status: StatusCode) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        payload.to_string(),
    )
        .into_response()
}

async fn static_asset(uri: axum::http::Uri) -> Response {
    let requested_path = uri.path().trim_start_matches('/');
    let requested_path = if requested_path.is_empty() {
        "index.html"
    } else {
        requested_path
    };
    let asset = FRONTEND_ASSETS
        .get_file(requested_path)
        .or_else(|| FRONTEND_ASSETS.get_file("index.html"));
    let Some(asset) = asset else {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    };
    let content_type = match asset.path().extension().and_then(|value| value.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, content_type)],
        asset.contents(),
    )
        .into_response()
}

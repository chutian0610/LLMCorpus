pub mod setup;

use axum::{
    Json, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use llmcorpus_core::{
    GitSyncService, RawResidencyService, RawTargetStatus, ResidencyError, SyncError,
};
use std::{path::PathBuf, sync::Arc};

use llmcorpus_core::{
    AreaAssignmentRequest, CandidateAreaPromotionRequest, CandidatePromotionRequest,
    CandidateRelationshipPromotionRequest, Config, DisputeCreationRequest,
    DisputeResolutionRequest, ExtractionService, FeedbackService, GraphRequest, HumanEditService,
    KnowledgeIndex, OpenAiCompatibleModelClient, OpenAiCompatibleQueryModelClient, ProposalError,
    ProposalKind, ProposalService, ProposalStatus, QueryRequest, QueryService, RawIngestionService,
    ReadingService, RuntimeStore, SearchQuery, Sensitivity, build_graph, shared_operation_lock,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const AUTHORIZATION_PREFIX: &str = "Bearer ";
pub const OPENAPI_SCHEMA: &str = include_str!("../assets/openapi.json");

pub const FRONTEND_ASSETS: include_dir::Dir<'static> =
    include_dir::include_dir!("$CARGO_MANIFEST_DIR/../../frontend/dist");

#[derive(Clone)]
pub struct AppState {
    config: Config,
    token: String,
    repository: PathBuf,
    store: RuntimeStore,
    ingestion: Arc<RawIngestionService>,
    extraction: Arc<ExtractionService>,
    proposals: Arc<ProposalService>,
    reading: Arc<ReadingService>,
    knowledge: Arc<KnowledgeIndex>,
    edits: Arc<HumanEditService>,
    query: Arc<QueryService>,
    feedback: Arc<FeedbackService>,
    residency: Arc<RawResidencyService>,
    git_sync: Arc<GitSyncService>,
}

#[derive(Debug, Deserialize)]
pub struct SearchParameters {
    pub q: String,
    pub statuses: Option<String>,
    pub max_sensitivity: Option<String>,
    pub types: Option<String>,
    pub area_id: Option<String>,
    pub topic: Option<String>,
    pub page_size: Option<usize>,
    pub offset: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct ProposalFilter {
    pub status: Option<String>,
    pub kind: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateProposalRequest {
    pub kind: String,
    pub candidate_id: Option<String>,
    pub candidate_relationship_id: Option<String>,
    pub candidate_area_id: Option<String>,
    pub target_area_id: Option<String>,
    pub object_id: Option<String>,
    pub primary_area_id: Option<String>,
    pub topics: Option<Vec<String>>,
    pub target_page_id: Option<String>,
    pub new_page_title: Option<String>,
    pub reason: Option<String>,
    pub actor: Option<String>,
    pub dispute_creation: Option<DisputeCreationRequest>,
    pub dispute_resolution: Option<DisputeResolutionRequest>,
}

#[derive(Debug, Deserialize)]
pub struct DisputeParameters {
    pub status: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ApproveProposalRequest {
    pub actor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RejectProposalRequest {
    pub actor: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct ScanEditsRequest {
    pub reason: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct GraphParameters {
    pub root: Option<String>,
    pub page_id: Option<String>,
    pub depth: Option<usize>,
    pub statuses: Option<String>,
    pub max_sensitivity: Option<String>,
    pub node_limit: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct QueryFilters {
    pub max_sensitivity: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct QueryLimits {
    pub search_results: Option<u32>,
    pub max_tool_calls: Option<u32>,
    pub max_output_tokens: Option<u32>,
}

#[derive(Debug, Deserialize)]
pub struct StartQueryRequest {
    pub query: String,
    pub session_id: Option<String>,
    pub filters: Option<QueryFilters>,
    pub limits: Option<QueryLimits>,
}

pub struct QueryRouterServices {
    pub extraction: Arc<ExtractionService>,
    pub proposal_service: Arc<ProposalService>,
    pub query: Arc<QueryService>,
    pub feedback: Arc<FeedbackService>,
}

#[derive(Debug, Deserialize)]
pub struct ConfirmFeedbackApiRequest {
    pub feedback_action: String,
    pub feedback_text: String,
    pub actor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateRelationshipProposalRequest {
    pub candidate_relationship_id: String,
    pub reason: Option<String>,
    pub actor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct RawLifecycleApiRequest {
    pub action: String,
    pub target_status: Option<String>,
    pub device_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct QuarantineEntry {
    #[serde(flatten)]
    pub record: llmcorpus_core::QuarantineRecord,
    pub content: Option<String>,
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
    let repository = repository.into();
    let extraction = Arc::new(ExtractionService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        Arc::new(OpenAiCompatibleModelClient::new(
            config.model.endpoint.clone(),
        )),
    ));
    let proposal_service = Arc::new(ProposalService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
    ));
    let query = Arc::new(
        QueryService::new(
            repository.clone(),
            config.clone(),
            store.clone(),
            Arc::new(OpenAiCompatibleQueryModelClient::new(&config)),
        )
        .expect("query service construction is valid"),
    );
    let feedback = Arc::new(FeedbackService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        proposal_service.clone(),
        Arc::new(OpenAiCompatibleModelClient::new(
            config.model.endpoint.clone(),
        )),
    ));
    create_router_with_query(
        config,
        repository,
        token,
        store,
        ingestion,
        QueryRouterServices {
            extraction,
            proposal_service,
            query,
            feedback,
        },
    )
}

pub fn create_router_with_extraction(
    config: Config,
    repository: impl Into<PathBuf>,
    token: impl Into<String>,
    store: RuntimeStore,
    ingestion: Arc<RawIngestionService>,
    extraction: Arc<ExtractionService>,
    proposal_service: Arc<ProposalService>,
) -> Router {
    let repository = repository.into();
    let query = Arc::new(
        QueryService::new(
            repository.clone(),
            config.clone(),
            store.clone(),
            Arc::new(OpenAiCompatibleQueryModelClient::new(&config)),
        )
        .expect("query service construction is valid"),
    );
    let feedback = Arc::new(FeedbackService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        proposal_service.clone(),
        Arc::new(OpenAiCompatibleModelClient::new(
            config.model.endpoint.clone(),
        )),
    ));
    create_router_with_query(
        config,
        repository,
        token,
        store,
        ingestion,
        QueryRouterServices {
            extraction,
            proposal_service,
            query,
            feedback,
        },
    )
}

pub fn create_router_with_query(
    config: Config,
    repository: impl Into<PathBuf>,
    token: impl Into<String>,
    store: RuntimeStore,
    ingestion: Arc<RawIngestionService>,
    services: QueryRouterServices,
) -> Router {
    let repository = repository.into();
    let reading = Arc::new(ReadingService::new(repository.clone(), store.clone()));
    let knowledge = Arc::new(KnowledgeIndex::new(repository.clone(), store.clone()));
    let edits = Arc::new(HumanEditService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
    ));
    let storage = ingestion.storage();
    let authority_operation_lock = shared_operation_lock();
    let residency = Arc::new(RawResidencyService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        storage,
        authority_operation_lock.clone(),
    ));
    let git_sync = Arc::new(GitSyncService::new(
        repository.clone(),
        config.clone(),
        store.clone(),
        authority_operation_lock,
    ));
    let state = AppState {
        config,
        token: token.into(),
        repository: repository.clone(),
        store,
        ingestion,
        extraction: services.extraction,
        proposals: services.proposal_service,
        reading,
        knowledge,
        edits,
        query: services.query,
        feedback: services.feedback,
        residency,
        git_sync,
    };
    let api = Router::new()
        .route("/api/v1/status", get(status))
        .route("/api/v1/setup/status", get(setup_status))
        .route("/api/v1/raw-inbox/scan", post(scan))
        .route("/api/v1/raws", get(raws))
        .route("/api/v1/raws/{raw_id}", get(raw))
        .route("/api/v1/raws/{raw_id}/lifecycle", post(raw_lifecycle))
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
        .route("/api/v1/proposals", get(proposals).post(create_proposal))
        .route("/api/v1/proposals/{proposal_id}", get(proposal))
        .route(
            "/api/v1/proposals/{proposal_id}/approve",
            post(approve_proposal),
        )
        .route(
            "/api/v1/proposals/{proposal_id}/reject",
            post(reject_proposal),
        )
        .route("/api/v1/assertions", get(assertions))
        .route("/api/v1/areas", get(areas))
        .route("/api/v1/areas/{area_id}", get(area))
        .route("/api/v1/disputes", get(disputes))
        .route("/api/v1/disputes/{dispute_id}", get(dispute))
        .route("/api/v1/search", get(search))
        .route("/api/v1/objects/{object_id}", get(object))
        .route("/api/v1/pages/{page_id}", get(page))
        .route("/api/v1/assertions/{assertion_id}", get(assertion))
        .route("/api/v1/index/rebuild", post(rebuild_index))
        .route("/api/v1/edits/scan", post(scan_edits))
        .route("/api/v1/quarantine", get(quarantine))
        .route("/api/v1/quarantine/{quarantine_id}", get(quarantine_entry))
        .route(
            "/api/v1/candidate-relationships",
            get(candidate_relationships),
        )
        .route("/api/v1/relationships", get(relationships))
        .route("/api/v1/graph", get(graph))
        .route("/api/v1/query", post(start_query))
        .route("/api/v1/query/runs/{run_id}", get(query_run))
        .route(
            "/api/v1/query/runs/{run_id}/feedback",
            get(query_feedback).post(confirm_feedback),
        )
        .route("/api/v1/openapi.json", get(openapi))
        .route("/api/v1/sync/status", get(sync_status))
        .route("/api/v1/sync/run", post(run_sync))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_bearer,
        ));
    Router::new()
        .route("/healthz", get(health))
        .merge(api)
        .fallback(static_asset)
        .with_state(state)
}

async fn require_bearer(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if authorize(&state, request.headers()).is_err() {
        return unauthorized();
    }
    next.run(request).await
}

async fn chunks(State(state): State<AppState>) -> Response {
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

async fn chunk(State(state): State<AppState>, Path(chunk_id): Path<String>) -> Response {
    match state.reading.chunk(&chunk_id) {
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

async fn chunk_set(State(state): State<AppState>, Path(chunk_set_id): Path<String>) -> Response {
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
    Json(references): Json<Vec<llmcorpus_core::CitationReference>>,
) -> Response {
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

async fn scan(State(state): State<AppState>) -> Response {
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

async fn raws(State(state): State<AppState>) -> Response {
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

async fn raw(State(state): State<AppState>, Path(raw_id): Path<String>) -> Response {
    match state.store.get_raw(&raw_id) {
        Ok(Some(raw)) => {
            let residency = state.store.raw_residency(&raw_id).ok().flatten();
            let mut payload = serde_json::to_value(raw).unwrap_or(Value::Null);
            if let Some(residency) = residency
                && let Ok(residency) = serde_json::to_value(residency)
                && let Some(object) = payload.as_object_mut()
            {
                object.insert("residency".to_string(), residency);
            }
            envelope(
                json!({ "data": payload, "error": Value::Null }),
                StatusCode::OK,
            )
        }
        Ok(None) => error_response("RAW_NOT_FOUND", "Raw does not exist", StatusCode::NOT_FOUND),
        Err(error) => error_response(
            "RAW_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn raw_lifecycle(
    State(state): State<AppState>,
    Path(raw_id): Path<String>,
    Json(request): Json<RawLifecycleApiRequest>,
) -> Response {
    let service = state.residency.clone();
    let restore_request = request.action == "restore";
    let result = tokio::task::spawn_blocking(move || match request.action.as_str() {
        "set" => {
            let target =
                request
                    .target_status
                    .as_deref()
                    .ok_or_else(|| ResidencyError::Invalid {
                        message: "target_status is required".to_string(),
                    })?;
            let target = match target {
                "active" => RawTargetStatus::Active,
                "pinned" => RawTargetStatus::Pinned,
                "archived" => RawTargetStatus::Archived,
                _ => {
                    return Err(ResidencyError::Invalid {
                        message: target.to_string(),
                    });
                }
            };
            service.set_lifecycle(&raw_id, target)
        }
        "restore" => {
            let target = match request.target_status.as_deref() {
                Some("active") => RawTargetStatus::Active,
                Some("pinned") => RawTargetStatus::Pinned,
                _ => {
                    return Err(ResidencyError::Invalid {
                        message: "restore target is invalid".to_string(),
                    });
                }
            };
            service.request_restore(&raw_id, target)
        }
        "cancel_restore" => service.cancel_restore(
            &raw_id,
            request
                .device_id
                .as_deref()
                .ok_or_else(|| ResidencyError::Invalid {
                    message: "device_id is required".to_string(),
                })?,
        ),
        _ => Err(ResidencyError::Invalid {
            message: request.action,
        }),
    })
    .await
    .map_err(|error| {
        ResidencyError::Config(llmcorpus_core::ConfigError::Other(anyhow::anyhow!(
            error.to_string()
        )))
    })
    .and_then(|result| result);
    match result {
        Ok(record) => envelope(
            json!({ "data": record, "error": Value::Null }),
            if restore_request {
                StatusCode::ACCEPTED
            } else {
                StatusCode::OK
            },
        ),
        Err(ResidencyError::Noop) => error_response(
            "raw_lifecycle_noop",
            "Raw lifecycle transition is a no-op",
            StatusCode::CONFLICT,
        ),
        Err(ResidencyError::RawNotFound { .. }) => {
            error_response("RAW_NOT_FOUND", "Raw does not exist", StatusCode::NOT_FOUND)
        }
        Err(ResidencyError::Busy) => error_response(
            "raw_lifecycle_busy",
            "Another lifecycle operation is running",
            StatusCode::CONFLICT,
        ),
        Err(error) => error_response(
            "raw_lifecycle_invalid",
            &error.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    }
}

async fn sync_status(State(state): State<AppState>) -> Response {
    match state.store.git_sync_status() {
        Ok(status) => envelope(
            json!({ "data": status, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "SYNC_STATUS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn run_sync(State(state): State<AppState>) -> Response {
    let service = state.git_sync.clone();
    match tokio::task::spawn_blocking(move || service.run_once()).await {
        Ok(Ok(status)) => envelope(
            json!({ "data": status, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(Err(SyncError::Busy)) => error_response(
            "SYNC_BUSY",
            "Another Git sync operation is running",
            StatusCode::CONFLICT,
        ),
        Ok(Err(error)) => error_response(
            "SYNC_FAILED",
            &error.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        Err(error) => error_response(
            "SYNC_FAILED",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn tasks(State(state): State<AppState>) -> Response {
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

async fn sources(State(state): State<AppState>) -> Response {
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

async fn source(State(state): State<AppState>, Path(source_id): Path<String>) -> Response {
    let result = state.reading.source(&source_id).and_then(|source| {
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

async fn run_extraction(State(state): State<AppState>) -> Response {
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

async fn extraction_records(State(state): State<AppState>) -> Response {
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
    Path(extraction_id): Path<String>,
) -> Response {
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

async fn status(State(state): State<AppState>) -> Response {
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

async fn setup_status(State(state): State<AppState>) -> Response {
    envelope(
        json!({
            "data": {
                "bound": true,
                "repository": state.repository.to_string_lossy(),
                "default_model_endpoint": llmcorpus_core::DEFAULT_MODEL_ENDPOINT,
            },
            "error": Value::Null
        }),
        StatusCode::OK,
    )
}

async fn proposals(
    State(state): State<AppState>,
    Query(filter): Query<ProposalFilter>,
) -> Response {
    let status = match filter.status.as_deref() {
        Some(value) => match value.parse::<ProposalStatus>() {
            Ok(status) => Some(status),
            Err(()) => {
                return error_response(
                    "INVALID_PROPOSAL_FILTER",
                    &format!("unknown proposal status: {value}"),
                    StatusCode::BAD_REQUEST,
                );
            }
        },
        None => None,
    };
    let kind = match filter.kind.as_deref() {
        Some(value) => match value.parse::<ProposalKind>() {
            Ok(kind) => Some(kind),
            Err(()) => {
                return error_response(
                    "INVALID_PROPOSAL_FILTER",
                    &format!("unknown proposal kind: {value}"),
                    StatusCode::BAD_REQUEST,
                );
            }
        },
        None => None,
    };
    match state.proposals.list(status, kind) {
        Ok(proposals) => envelope(
            json!({ "data": proposals, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "PROPOSALS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn proposal(State(state): State<AppState>, Path(proposal_id): Path<String>) -> Response {
    match state.proposals.get(&proposal_id) {
        Ok(Some(proposal)) => envelope(
            json!({ "data": proposal, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "PROPOSAL_NOT_FOUND",
            "the proposal does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "PROPOSAL_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn scan_edits(
    State(state): State<AppState>,
    request: Option<Json<ScanEditsRequest>>,
) -> Response {
    let reason = request.and_then(|Json(request)| request.reason);
    match state.edits.capture(reason.as_deref()) {
        Ok(report) => envelope(
            json!({ "data": report, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "EDIT_SCAN_FAILED",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn quarantine(State(state): State<AppState>) -> Response {
    match state.edits.quarantine_records() {
        Ok(records) => envelope(
            json!({ "data": records, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "QUARANTINE_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn quarantine_entry(
    State(state): State<AppState>,
    Path(quarantine_id): Path<String>,
) -> Response {
    match state.edits.quarantine_record(&quarantine_id) {
        Ok(Some((record, content))) => envelope(
            json!({
                "data": QuarantineEntry { record, content },
                "error": Value::Null
            }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "QUARANTINE_NOT_FOUND",
            "the quarantined edit does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "QUARANTINE_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn candidate_relationships(State(state): State<AppState>) -> Response {
    match state.reading.candidate_relationships() {
        Ok(candidates) => envelope(
            json!({ "data": candidates, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "CANDIDATE_RELATIONSHIPS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn relationships(State(state): State<AppState>) -> Response {
    match state.store.list_relationships() {
        Ok(records) => envelope(
            json!({ "data": records, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "RELATIONSHIPS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn graph(
    State(state): State<AppState>,
    Query(parameters): Query<GraphParameters>,
) -> Response {
    let Some(root) = parameters
        .root
        .clone()
        .or_else(|| parameters.page_id.clone())
        .filter(|root| !root.trim().is_empty())
    else {
        return error_response(
            "GRAPH_ROOT_REQUIRED",
            "the graph needs a root object id",
            StatusCode::BAD_REQUEST,
        );
    };
    let max_sensitivity = match parameters.max_sensitivity.as_deref() {
        Some(value) => match parse_sensitivity(value) {
            Ok(sensitivity) => sensitivity,
            Err(unknown) => {
                return error_response(
                    "INVALID_SENSITIVITY",
                    &format!("unknown sensitivity: {unknown}"),
                    StatusCode::BAD_REQUEST,
                );
            }
        },
        None => state.config.sensitivity.max_searchable,
    };
    let mut request = GraphRequest::new(root, max_sensitivity);
    if let Some(depth) = parameters.depth {
        request.depth = depth.min(3);
    }
    if let Some(statuses) = &parameters.statuses {
        request.statuses = statuses
            .split(',')
            .map(|status| status.trim().to_string())
            .filter(|status| !status.is_empty())
            .collect();
    }
    if let Some(node_limit) = parameters.node_limit {
        request.node_limit = node_limit.clamp(1, llmcorpus_core::GRAPH_NODE_LIMIT);
    }
    match build_graph(&state.store, &state.repository, &request) {
        Ok(graph) => envelope(
            json!({ "data": graph, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "GRAPH_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn start_query(
    State(state): State<AppState>,
    Json(request): Json<StartQueryRequest>,
) -> Response {
    if request.query.trim().is_empty() {
        return error_response(
            "QUERY_REQUIRED",
            "query cannot be empty",
            StatusCode::BAD_REQUEST,
        );
    }
    let max_sensitivity = request
        .filters
        .as_ref()
        .and_then(|filters| filters.max_sensitivity.as_deref());
    let max_sensitivity = match max_sensitivity {
        Some(value) => match parse_sensitivity(value) {
            Ok(sensitivity) => sensitivity,
            Err(unknown) => {
                return error_response(
                    "INVALID_SENSITIVITY",
                    &format!("unknown sensitivity: {unknown}"),
                    StatusCode::BAD_REQUEST,
                );
            }
        },
        None => state.config.sensitivity.max_searchable,
    };
    let invalid_limit = request.limits.as_ref().is_some_and(|limits| {
        limits.search_results == Some(0)
            || limits.max_tool_calls == Some(0)
            || limits.max_output_tokens == Some(0)
    });
    if invalid_limit {
        return error_response(
            "INVALID_QUERY_LIMIT",
            "query limits must be greater than zero",
            StatusCode::BAD_REQUEST,
        );
    }
    let mut query_request = QueryRequest::new(request.query, request.session_id);
    query_request.max_sensitivity = max_sensitivity;
    query_request.max_tool_calls = request
        .limits
        .as_ref()
        .and_then(|limits| limits.max_tool_calls);
    query_request.max_search_results = request
        .limits
        .as_ref()
        .and_then(|limits| limits.search_results);
    query_request.max_output_tokens = request
        .limits
        .as_ref()
        .and_then(|limits| limits.max_output_tokens);
    match state.query.run(query_request).await {
        Ok(record) => envelope(
            json!({
                "data": serde_json::to_value(record).unwrap_or(Value::Null),
                "error": Value::Null
            }),
            StatusCode::CREATED,
        ),
        Err(error) => error_response(
            "QUERY_FAILED",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn query_run(State(state): State<AppState>, Path(run_id): Path<String>) -> Response {
    match state.store.get_query_run(&run_id) {
        Ok(Some(record)) => envelope(
            json!({
                "data": serde_json::to_value(record).unwrap_or(Value::Null),
                "error": Value::Null
            }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "QUERY_RUN_NOT_FOUND",
            "Query Run does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "QUERY_RUN_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn confirm_feedback(
    State(state): State<AppState>,
    Path(run_id): Path<String>,
    Json(request): Json<ConfirmFeedbackApiRequest>,
) -> Response {
    match state
        .feedback
        .confirm(
            &run_id,
            llmcorpus_core::ConfirmFeedbackRequest {
                feedback_action: request.feedback_action,
                feedback_text: request.feedback_text,
                actor: request.actor,
            },
        )
        .await
    {
        Ok(confirmation) => envelope(
            json!({
                "data": serde_json::to_value(confirmation).unwrap_or(Value::Null),
                "error": Value::Null
            }),
            StatusCode::CREATED,
        ),
        Err(error) => error_response(
            "FEEDBACK_CAPTURE_FAILED",
            &error.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    }
}

async fn query_feedback(State(state): State<AppState>, Path(run_id): Path<String>) -> Response {
    if state.store.get_query_run(&run_id).ok().flatten().is_none() {
        return error_response(
            "QUERY_RUN_NOT_FOUND",
            "Query Run does not exist",
            StatusCode::NOT_FOUND,
        );
    }
    let result = (|| -> Result<serde_json::Value, llmcorpus_core::ConfigError> {
        let interactions = state.store.list_interaction_raws_for_run(&run_id)?;
        let extractions = state.store.list_feedback_extractions_for_run(&run_id)?;
        Ok(json!({ "interactions": interactions, "extractions": extractions }))
    })();
    match result {
        Ok(data) => envelope(
            json!({ "data": data, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "FEEDBACK_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn create_proposal(
    State(state): State<AppState>,
    Json(request): Json<CreateProposalRequest>,
) -> Response {
    if request.kind == ProposalKind::CandidateAreaPromotion.as_str() {
        let Some(candidate_area_id) = request.candidate_area_id.clone() else {
            return error_response(
                "CANDIDATE_AREA_REQUIRED",
                "an area promotion needs a candidate_area_id",
                StatusCode::BAD_REQUEST,
            );
        };
        let result =
            state
                .proposals
                .create_candidate_area_promotion(CandidateAreaPromotionRequest {
                    candidate_area_id,
                    target_area_id: request.target_area_id.clone(),
                    reason: request.reason.clone(),
                    actor: request
                        .actor
                        .clone()
                        .unwrap_or_else(|| "local-user".to_string()),
                });
        return match result {
            Ok(proposal) => envelope(
                json!({ "data": proposal, "error": Value::Null }),
                StatusCode::CREATED,
            ),
            Err(error) => proposal_error(&error),
        };
    }
    if request.kind == ProposalKind::AreaAssignment.as_str() {
        let Some(object_id) = request.object_id.clone() else {
            return error_response(
                "CLASSIFICATION_OBJECT_REQUIRED",
                "an area assignment needs an object_id",
                StatusCode::BAD_REQUEST,
            );
        };
        let result = state
            .proposals
            .create_area_assignment(AreaAssignmentRequest {
                object_id,
                primary_area_id: request.primary_area_id.clone(),
                topics: request.topics.clone().unwrap_or_default(),
                reason: request.reason.clone(),
                actor: request
                    .actor
                    .clone()
                    .unwrap_or_else(|| "local-user".to_string()),
            });
        return match result {
            Ok(proposal) => envelope(
                json!({ "data": proposal, "error": Value::Null }),
                StatusCode::CREATED,
            ),
            Err(error) => proposal_error(&error),
        };
    }
    if request.kind == ProposalKind::CandidateRelationshipPromotion.as_str() {
        let Some(candidate_relationship_id) = request.candidate_relationship_id.clone() else {
            return error_response(
                "CANDIDATE_RELATIONSHIP_REQUIRED",
                "a relationship promotion needs a candidate_relationship_id",
                StatusCode::BAD_REQUEST,
            );
        };
        let result = state.proposals.create_candidate_relationship_promotion(
            CandidateRelationshipPromotionRequest {
                candidate_relationship_id,
                reason: request.reason.clone(),
                actor: request
                    .actor
                    .clone()
                    .unwrap_or_else(|| "local-user".to_string()),
            },
        );
        return match result {
            Ok(proposal) => envelope(
                json!({ "data": proposal, "error": Value::Null }),
                StatusCode::CREATED,
            ),
            Err(error) => proposal_error(&error),
        };
    }
    if request.kind == ProposalKind::DisputeCreation.as_str() {
        let Some(mut creation) = request.dispute_creation else {
            return error_response(
                "DISPUTE_CREATION_REQUIRED",
                "dispute creation needs a dispute_creation object",
                StatusCode::BAD_REQUEST,
            );
        };
        creation.actor = request
            .actor
            .clone()
            .unwrap_or_else(|| "local-user".to_string());
        let result = state.proposals.create_dispute(creation);
        return match result {
            Ok(proposal) => envelope(
                json!({ "data": proposal, "error": Value::Null }),
                StatusCode::CREATED,
            ),
            Err(error) => proposal_error(&error),
        };
    }
    if request.kind == ProposalKind::DisputeResolution.as_str() {
        let Some(mut resolution) = request.dispute_resolution else {
            return error_response(
                "DISPUTE_RESOLUTION_REQUIRED",
                "dispute resolution needs a dispute_resolution object",
                StatusCode::BAD_REQUEST,
            );
        };
        resolution.actor = request
            .actor
            .clone()
            .unwrap_or_else(|| "local-user".to_string());
        let result = state.proposals.create_dispute_resolution(resolution);
        return match result {
            Ok(proposal) => envelope(
                json!({ "data": proposal, "error": Value::Null }),
                StatusCode::CREATED,
            ),
            Err(error) => proposal_error(&error),
        };
    }
    if request.kind != ProposalKind::CandidateAssertionPromotion.as_str() {
        return error_response(
            "UNSUPPORTED_PROPOSAL_KIND",
            &format!("proposal kind {} is not supported yet", request.kind),
            StatusCode::BAD_REQUEST,
        );
    }
    let Some(candidate_id) = request.candidate_id.clone() else {
        return error_response(
            "CANDIDATE_REQUIRED",
            "a candidate promotion needs a candidate_id",
            StatusCode::BAD_REQUEST,
        );
    };
    let result = state
        .proposals
        .create_candidate_promotion(CandidatePromotionRequest {
            candidate_id,
            target_page_id: request.target_page_id.clone(),
            new_page_title: request.new_page_title.clone(),
            reason: request.reason.clone(),
            actor: request
                .actor
                .clone()
                .unwrap_or_else(|| "local-user".to_string()),
        });
    match result {
        Ok(proposal) => envelope(
            json!({ "data": proposal, "error": Value::Null }),
            StatusCode::CREATED,
        ),
        Err(error) => proposal_error(&error),
    }
}

async fn approve_proposal(
    State(state): State<AppState>,
    Path(proposal_id): Path<String>,
    request: Option<Json<ApproveProposalRequest>>,
) -> Response {
    let actor = request
        .and_then(|Json(request)| request.actor)
        .unwrap_or_else(|| "local-user".to_string());
    match state.proposals.approve(&proposal_id, &actor).await {
        Ok(outcome) => envelope(
            json!({ "data": outcome, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => proposal_error(&error),
    }
}

async fn reject_proposal(
    State(state): State<AppState>,
    Path(proposal_id): Path<String>,
    request: Option<Json<RejectProposalRequest>>,
) -> Response {
    let actor = request
        .as_ref()
        .and_then(|Json(request)| request.actor.clone())
        .unwrap_or_else(|| "local-user".to_string());
    let reason = request
        .and_then(|Json(request)| request.reason)
        .unwrap_or_else(|| "rejected by the reviewer".to_string());
    match state.proposals.reject(&proposal_id, &actor, &reason).await {
        Ok(outcome) => envelope(
            json!({ "data": outcome, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => proposal_error(&error),
    }
}

async fn search(
    State(state): State<AppState>,
    Query(parameters): Query<SearchParameters>,
) -> Response {
    if parameters.q.trim().is_empty() {
        return error_response(
            "SEARCH_QUERY_REQUIRED",
            "the search query is empty",
            StatusCode::BAD_REQUEST,
        );
    }
    let max_sensitivity = match parameters.max_sensitivity.as_deref() {
        Some(value) => match parse_sensitivity(value) {
            Ok(sensitivity) => sensitivity,
            Err(unknown) => {
                return error_response(
                    "INVALID_SENSITIVITY",
                    &format!("unknown sensitivity: {unknown}"),
                    StatusCode::BAD_REQUEST,
                );
            }
        },
        None => state.config.sensitivity.max_searchable,
    };
    let mut query = SearchQuery::new(parameters.q.clone(), max_sensitivity);
    if let Some(statuses) = &parameters.statuses {
        query.statuses = statuses
            .split(',')
            .map(|status| status.trim().to_string())
            .filter(|status| !status.is_empty())
            .collect();
    }
    if let Some(types) = &parameters.types {
        query.object_types = types
            .split(',')
            .map(|object_type| object_type.trim().to_string())
            .filter(|object_type| !object_type.is_empty())
            .collect();
    }
    query.area_id = parameters.area_id.clone();
    query.topic = parameters.topic.clone();
    if let Some(page_size) = parameters.page_size {
        query.page_size = page_size.clamp(1, 100);
    }
    query.offset = parameters.offset.unwrap_or(0);
    match state.store.search(&query) {
        Ok(results) => envelope(
            json!({ "data": { "query": results.query, "mode": "grouped", "total": results.total, "returned": results.returned, "groups": results.groups }, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "SEARCH_FAILED",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn object(State(state): State<AppState>, Path(object_id): Path<String>) -> Response {
    match state.reading.object(&object_id) {
        Ok(Some(object)) => envelope(
            json!({ "data": object, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "OBJECT_NOT_FOUND",
            "the object does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "OBJECT_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn page(State(state): State<AppState>, Path(page_id): Path<String>) -> Response {
    match state.reading.page(&page_id) {
        Ok(Some(page)) => envelope(
            json!({ "data": page, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "PAGE_NOT_FOUND",
            "the Wiki Page does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "PAGE_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn assertion(State(state): State<AppState>, Path(assertion_id): Path<String>) -> Response {
    match state.reading.assertion(&assertion_id) {
        Ok(Some(assertion)) => envelope(
            json!({ "data": assertion, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "ASSERTION_NOT_FOUND",
            "the Assertion does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "ASSERTION_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn disputes(
    State(state): State<AppState>,
    Query(parameters): Query<DisputeParameters>,
) -> Response {
    match state.reading.disputes(parameters.status.as_deref()) {
        Ok(disputes) => envelope(
            json!({ "data": disputes, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "DISPUTES_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn dispute(State(state): State<AppState>, Path(dispute_id): Path<String>) -> Response {
    match state.reading.dispute(&dispute_id) {
        Ok(Some(dispute)) => envelope(
            json!({ "data": dispute, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "DISPUTE_NOT_FOUND",
            "the Dispute Page does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "DISPUTE_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn rebuild_index(State(state): State<AppState>) -> Response {
    match state.knowledge.rebuild() {
        Ok(report) => envelope(
            json!({ "data": report, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "INDEX_REBUILD_FAILED",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn assertions(State(state): State<AppState>) -> Response {
    match state.store.list_assertions() {
        Ok(assertions) => envelope(
            json!({ "data": assertions, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "ASSERTIONS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn areas(State(state): State<AppState>) -> Response {
    match state.reading.areas() {
        Ok(catalog) => envelope(
            json!({ "data": catalog, "error": Value::Null }),
            StatusCode::OK,
        ),
        Err(error) => error_response(
            "AREAS_UNAVAILABLE",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

async fn area(State(state): State<AppState>, Path(area_id): Path<String>) -> Response {
    match state.reading.area(&area_id) {
        Ok(Some(area)) => envelope(
            json!({ "data": area, "error": Value::Null }),
            StatusCode::OK,
        ),
        Ok(None) => error_response(
            "AREA_NOT_FOUND",
            "the confirmed Area does not exist",
            StatusCode::NOT_FOUND,
        ),
        Err(error) => error_response(
            "AREA_UNAVAILABLE",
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

async fn openapi() -> Response {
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

pub(crate) fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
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

/// Reads one sensitivity class from a request parameter.
fn parse_sensitivity(value: &str) -> Result<Sensitivity, String> {
    match value {
        "local-only" => Ok(Sensitivity::LocalOnly),
        "private" => Ok(Sensitivity::Private),
        "public" => Ok(Sensitivity::Public),
        value => Err(value.to_string()),
    }
}

pub(crate) fn error_response(code: &str, message: &str, status: StatusCode) -> Response {
    let payload = json!({
        "data": Value::Null,
        "error": {"code": code, "message": message, "details": []}
    });
    envelope(payload, status)
}

fn proposal_error(error: &ProposalError) -> Response {
    match error {
        ProposalError::NotFound { .. } => error_response(
            "PROPOSAL_NOT_FOUND",
            &error.to_string(),
            StatusCode::NOT_FOUND,
        ),
        ProposalError::CandidateNotFound { .. } => error_response(
            "CANDIDATE_NOT_FOUND",
            &error.to_string(),
            StatusCode::NOT_FOUND,
        ),
        ProposalError::CandidateRelationship { .. } => error_response(
            "CANDIDATE_RELATIONSHIP_INVALID",
            &error.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        ProposalError::CandidateArea { .. } => error_response(
            "CANDIDATE_AREA_INVALID",
            &error.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        ProposalError::Dispute { .. } => error_response(
            "DISPUTE_INVALID",
            &error.to_string(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        ProposalError::Invalid { .. } => {
            let payload = json!({
                "data": Value::Null,
                "error": {
                    "code": "VALIDATION_FAILED",
                    "message": error.to_string(),
                    "details": error
                        .details()
                        .iter()
                        .map(|reason| json!({"reason": reason}))
                        .collect::<Vec<_>>()
                }
            });
            envelope(payload, StatusCode::UNPROCESSABLE_ENTITY)
        }
        ProposalError::Config(error) => error_response(
            "PROPOSAL_FAILED",
            &error.to_string(),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    }
}

pub(crate) fn envelope(payload: Value, status: StatusCode) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/json")],
        payload.to_string(),
    )
        .into_response()
}

pub(crate) async fn static_asset(uri: axum::http::Uri) -> Response {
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

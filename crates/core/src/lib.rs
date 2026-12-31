pub mod areas;
pub mod chunks;
pub mod config;
pub mod device;
pub mod dispute_index;
pub mod disputes;
pub mod edits;
pub mod extraction;
pub mod feedback;
pub mod git;
pub mod git_sync;
pub mod ids;
pub mod ingestion;
pub mod knowledge_index;
pub mod markdown;
pub mod proposal_index;
pub mod proposals;
pub mod query;
pub mod raw_residency;
pub mod reading;
pub mod relationship_index;
pub mod relationships;
pub mod repo;
pub mod runtime;
pub mod search;
pub mod setup;
pub mod storage;
pub mod wiki;

pub use areas::{
    AreaLineageEntry, AreaPageDocument, AreaPageFrontmatter, AreaPageLink, AreaView,
    area_page_path, area_view, list_area_documents, parse_area_page, render_area_page,
};
pub use chunks::{
    CHUNKING_ALGORITHM, ChunkDraft, ChunkRecord, ChunkSetManifest, ChunkSetRecord,
    CitationReference, CitationValidationError, segment_markdown,
};
pub use config::{
    Config, DEFAULT_MODEL_ENDPOINT, GitSyncStrategy, LoopbackSocketAddr, ModelConfig,
    QueryAgentConfig, QueryAgentFramework, RuntimeConfig, Sensitivity, SensitivityConfig,
    SyncConfig, TasksConfig, ToolConfig, ToolsConfig, WebDavConfig, validate_model_endpoint,
};
pub use device::{DEVICE_ID_PREFIX, ensure_device_identity, validate_device_identity};
pub use disputes::{
    DISPUTE_ID_PREFIX, DISPUTE_OUTCOMES, DISPUTE_STATUSES, DisputePageDocument,
    DisputePageFrontmatter, dispute_page_path, list_dispute_documents, parse_dispute_page,
    render_dispute_page,
};
pub use edits::{
    ASSERTION_STATUSES, EditError, EditObservation, EditOutcome, EditScanReport, EditState,
    EditValidation, HumanEditService, OBJECT_STATUSES, QuarantineRecord, ValidationProblem,
    WATCHED_DIRECTORIES,
};
pub use extraction::{
    CandidateAreaHint, CandidateAssertion, CandidateRelationship, CandidateTopicHint,
    ExtractionRecord, ExtractionReport, ExtractionService, IngestionModelClient,
    ModelCompletionRequest, ModelCompletionResponse, ModelUsage, OpenAiCompatibleModelClient,
    PROMPT_SCHEMA_VERSION, PROMPT_TEMPLATE, PROMPT_TEMPLATE_ID, SourceManifest, SourceRecord,
    parse_source_manifest, render_source_page,
};
pub use feedback::{
    ConfirmFeedbackRequest, FEEDBACK_PROMPT_SCHEMA_VERSION, FEEDBACK_PROMPT_TEMPLATE,
    FEEDBACK_PROMPT_TEMPLATE_ID, FeedbackAction, FeedbackConfirmation, FeedbackService,
};
pub use git_sync::{GitSyncService, SyncError, retry_due, shared_operation_lock};
pub use ids::StableId;
pub use ingestion::{
    RAW_LIFECYCLE_STATUSES, RAW_RESTORE_TARGETS, RawIngestionReport, RawIngestionService,
    RawManifest, RawManifestDeduplication, RawManifestLifecycle, RawManifestStorage,
    RawRestoreRequest, parse_raw_manifest, render_raw_manifest,
};
pub use knowledge_index::{KnowledgeIndex, RebuildReport};
pub use proposals::{
    ApplicationResult, ApplyFault, AreaAssignmentRequest, AssertionRecord,
    CandidateAreaPromotionRequest, CandidatePromotionRequest, CandidateRecord,
    CandidateRelationshipPromotionRequest, DisputeCreationRequest, DisputeResolutionOutcome,
    DisputeResolutionRequest, DisputeSynthesisAssertion, DisputeTargetStatus, HumanEditRequest,
    ObjectRecord, ProposalApplication, ProposalApplicationOutcome, ProposalDocument, ProposalError,
    ProposalFrontmatter, ProposalKind, ProposalRecord, ProposalService, ProposalStatus,
    ProposalTarget, ProposalView,
};
pub use query::{
    OpenAiCompatibleQueryModelClient, QueryModelClient, QueryModelResponse, QueryRequest,
    QueryService, QueryTool, ToolExecution,
};
pub use raw_residency::{RawResidencyService, RawTargetStatus, ResidencyError};
pub use reading::{
    AssertionView, CandidateRelationshipSummary, ChunkLineage, ChunkView, CitationAnchor,
    DisputeAssertionView, DisputeView, ObjectView, PageView, RawManifestSummary, ReadingService,
    SourceView,
};
pub use relationships::{
    DEFAULT_GRAPH_DEPTH, DEFAULT_GRAPH_STATUSES, GRAPH_NODE_LIMIT, GraphEdge, GraphNode,
    GraphRequest, GraphView, NavigationLink, RELATIONSHIP_ID_PREFIX, RELATIONSHIP_STATUSES,
    RelationshipRecord, SOURCE_RELATION_TYPES, WIKI_RELATION_TYPES, build_graph,
    list_relationship_documents, parse_relationship, relation_vocabulary, relationship_path,
    render_relationship, validate_relation_type,
};
pub use repo::{
    ConfigError, api_token_path, generate_api_token, initialize_repository,
    initialize_repository_with_model,
};
pub use runtime::{
    DaemonLock, FeedbackExtraction, GitSyncStatus, InteractionRaw, QueryTokenUsage, RawOrigin,
    RawRecord, RawResidencyRecord, RuntimeStatus, RuntimeStore,
};
pub use search::{
    DEFAULT_SEARCH_STATUSES, SearchDocument, SearchGroup, SearchHit, SearchQuery, SearchResults,
};
pub use setup::{
    RepositoryInspection, binding_pointer_path_in, clear_binding, clear_binding_in,
    create_knowledge_base, daemon_state_root, default_runtime_home, default_runtime_home_in,
    effective_token, expand_home, initialize_git_work_tree, inside_git_work_tree,
    inspect_repository, read_binding, read_binding_in, runtime_root, write_binding,
    write_binding_in,
};
pub use storage::{
    DisabledStorage, FailingStorage, MemoryStorage, RawBlobStorage, RawObjectHead, StorageError,
    WebDavStorage,
};
pub use wiki::{
    AssertionBlock, WikiPageDocument, WikiPageFrontmatter, WikiPageSource, parse_wiki_page,
    render_assertion, render_wiki_page, wiki_page_path,
};

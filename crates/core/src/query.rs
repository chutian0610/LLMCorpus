use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

use async_trait::async_trait;
use graph_flow::{
    Context, ExecutionStatus, FlowRunner, GraphBuilder, NextAction, Session, SessionStorage, Task,
    TaskResult,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    chunks::CitationReference,
    config::{Config, Sensitivity},
    extraction::IngestionModelClient,
    reading::ReadingService,
    relationships::{GraphRequest, build_graph},
    repo::ConfigError,
    runtime::{
        QueryAttemptedRetrieval, QueryCitation, QueryRunRecord, QueryTokenUsage,
        QueryToolInvocation, RuntimeStore, SaveQueryRunRecord,
    },
    search::SearchQuery,
};

const MAX_SESSION_CONTEXT_RUNS: usize = 5;
const GRAPH_NODE_LIMIT: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryTool {
    Search,
    ReadPage,
    ReadSource,
    ReadAssertion,
    InspectChunk,
    ExpandGraph,
    GetSessionContext,
    WebFetch,
    ReadLocalFile,
    ReadUserUpload,
}

impl QueryTool {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Search => "search",
            Self::ReadPage => "read_page",
            Self::ReadSource => "read_source",
            Self::ReadAssertion => "read_assertion",
            Self::InspectChunk => "inspect_chunk",
            Self::ExpandGraph => "expand_graph",
            Self::GetSessionContext => "get_session_context",
            Self::WebFetch => "web_fetch",
            Self::ReadLocalFile => "read_local_file",
            Self::ReadUserUpload => "read_user_upload",
        }
    }

    fn enabled(&self, config: &Config) -> bool {
        let enabled = match self {
            Self::Search => &config.tools.search,
            Self::ReadPage => &config.tools.read_page,
            Self::ReadSource => &config.tools.read_source,
            Self::ReadAssertion => &config.tools.read_assertion,
            Self::InspectChunk => &config.tools.inspect_chunk,
            Self::ExpandGraph => &config.tools.expand_graph,
            Self::GetSessionContext => &config.tools.get_session_context,
            Self::WebFetch => &config.tools.web_fetch,
            Self::ReadLocalFile => &config.tools.read_local_file,
            Self::ReadUserUpload => &config.tools.read_user_upload,
        };
        enabled.enabled
    }

    fn capability(&self) -> &'static str {
        match self {
            Self::Search => "full_text_search",
            Self::ReadPage => "read_wiki_page",
            Self::ReadSource => "read_source_page",
            Self::ReadAssertion => "read_assertion",
            Self::InspectChunk => "inspect_chunk",
            Self::ExpandGraph => "expand_governed_graph",
            Self::GetSessionContext => "read_query_session",
            Self::WebFetch => "web_fetch",
            Self::ReadLocalFile => "read_local_file",
            Self::ReadUserUpload => "read_user_upload",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct ToolGrant {
    grant_id: String,
    tool_name: String,
    capability: String,
    authorization_mode: String,
    max_result_size_bytes: u32,
    timeout_seconds: u64,
}

#[derive(Debug, Error)]
pub enum QueryError {
    #[error("tool is disabled")]
    ToolDisabled,
    #[error("tool call limit reached")]
    ToolLimitReached,
    #[error("tool result exceeds configured size")]
    ResultTooLarge,
    #[error("tool timeout exceeded")]
    ToolTimeout,
    #[error("citation {0} is outside the Evidence Bundle")]
    CitationOutsideBundle(usize),
    #[error("insufficient evidence")]
    InsufficientEvidence,
    #[error(transparent)]
    Repository(#[from] ConfigError),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
    #[error(transparent)]
    CitationValidation(#[from] crate::chunks::CitationValidationError),
    #[error(transparent)]
    Serialization(#[from] serde_json::Error),
}

struct RetrieveTask {
    service: Arc<QueryService>,
}

impl RetrieveTask {
    fn service_id() -> &'static str {
        "retrieve_evidence"
    }
}

struct AnswerTask {
    service: Arc<QueryService>,
}

impl AnswerTask {
    fn service_id() -> &'static str {
        "answer_with_evidence"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryModelResponse {
    pub answer_markdown: String,
    pub citation_ids: Vec<usize>,
    pub usage: QueryTokenUsage,
}

#[async_trait]
pub trait QueryModelClient: Send + Sync {
    async fn complete(
        &self,
        prompt: &str,
        max_output_tokens: u32,
    ) -> Result<QueryModelResponse, anyhow::Error>;
}

#[derive(Clone)]
pub struct OpenAiCompatibleQueryModelClient {
    inner: crate::extraction::OpenAiCompatibleModelClient,
    model: String,
    api_key_env: Option<String>,
}

impl OpenAiCompatibleQueryModelClient {
    pub fn new(config: &Config) -> Self {
        Self {
            inner: crate::extraction::OpenAiCompatibleModelClient::new(
                config.model.endpoint.clone(),
            ),
            model: config.model.query_model.clone(),
            api_key_env: config.model.api_key_env.clone(),
        }
    }
}

#[async_trait]
impl QueryModelClient for OpenAiCompatibleQueryModelClient {
    async fn complete(
        &self,
        prompt: &str,
        max_output_tokens: u32,
    ) -> Result<QueryModelResponse, anyhow::Error> {
        let api_key = self
            .api_key_env
            .as_ref()
            .and_then(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
        let client = self.inner.clone();
        let request = crate::extraction::ModelCompletionRequest {
            model: self.model.clone(),
            system_prompt: "Answer only from supplied governed evidence. Return JSON.".into(),
            user_prompt: prompt.to_string(),
            max_output_tokens,
            api_key,
        };
        let response = tokio::task::spawn_blocking(move || client.complete(&request)).await??;
        let value: Value = serde_json::from_str(response.content.trim())?;
        Ok(serde_json::from_value(value)?)
    }
}

struct SQLiteSessionStorage {
    store: RuntimeStore,
}

#[async_trait]
impl graph_flow::SessionStorage for SQLiteSessionStorage {
    async fn save(&self, mut session: graph_flow::Session) -> graph_flow::Result<()> {
        let existing_version = self
            .store
            .get_query_flow_session(&session.id)
            .map_err(|error| graph_flow::GraphError::StorageError(error.to_string()))?
            .map(|(_, _, _, _, version)| version);
        if existing_version.is_some_and(|version| version != session.version) {
            return Err(graph_flow::GraphError::SessionConflict(format!(
                "session {} stored version {} does not match {}",
                session.id,
                existing_version.unwrap_or_default(),
                session.version
            )));
        }
        session.version += 1;
        let serialized = serde_json::to_vec(&session)
            .map_err(|error| graph_flow::GraphError::StorageError(error.to_string()))?;
        let serialized = String::from_utf8(serialized)
            .map_err(|error| graph_flow::GraphError::StorageError(error.to_string()))?;
        self.store
            .save_query_flow_session(
                &session.id,
                &session.graph_id,
                &session.current_task_id,
                session.status_message.as_deref(),
                &serialized,
                session.version,
            )
            .map_err(|error| graph_flow::GraphError::StorageError(error.to_string()))
    }

    async fn get(&self, session_id: &str) -> graph_flow::Result<Option<graph_flow::Session>> {
        let Some((_, _, _, serialized, _)) = self
            .store
            .get_query_flow_session(session_id)
            .map_err(|error| graph_flow::GraphError::StorageError(error.to_string()))?
        else {
            return Ok(None);
        };
        serde_json::from_str(&serialized)
            .map(Some)
            .map_err(|error| graph_flow::GraphError::StorageError(error.to_string()))
    }

    async fn delete(&self, session_id: &str) -> graph_flow::Result<()> {
        self.store
            .delete_query_flow_session(session_id)
            .map_err(|error| graph_flow::GraphError::StorageError(error.to_string()))
    }
}

#[derive(Debug, Clone)]
pub struct QueryRequest {
    pub query: String,
    pub session_id: Option<String>,
    pub max_sensitivity: Sensitivity,
    pub max_tool_calls: Option<u32>,
    pub max_search_results: Option<u32>,
    pub max_output_tokens: Option<u32>,
}

impl QueryRequest {
    pub fn new(query: impl Into<String>, session_id: Option<String>) -> Self {
        Self {
            query: query.into(),
            session_id,
            max_sensitivity: Sensitivity::LocalOnly,
            max_tool_calls: None,
            max_search_results: None,
            max_output_tokens: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ToolExecution {
    pub state: String,
    pub result: Option<Value>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EvidenceCandidate {
    evidence_id: usize,
    assertion_id: String,
    chunk_id: String,
    chunk_set_id: String,
    chunk_sha256: String,
    source_id: String,
    original_raw_id: String,
    text: String,
}

#[derive(Debug)]
struct RunState {
    grant_id: String,
    run_id: String,
    session_id: Option<String>,
    query: String,
    max_sensitivity: Sensitivity,
    evidence_bundle: Vec<Value>,
    evidence_candidates: Vec<EvidenceCandidate>,
    attempted_retrieval: QueryAttemptedRetrieval,
    tool_call_count: usize,
    max_tool_calls: usize,
    max_search_results: usize,
    max_output_tokens: u32,
    grants: HashMap<String, ToolGrant>,
    state: String,
    error: Option<String>,
    citations: Vec<QueryCitation>,
    insufficient_evidence: bool,
    answer: Option<String>,
    created_at: String,
    completed_at: Option<String>,
    model_response: Option<QueryModelResponse>,
    sufficient_evidence: bool,
}

impl RunState {
    fn completed_at_marker(&mut self) {
        if self.completed_at.is_none() {
            self.completed_at = Some(timestamp());
        }
    }

    fn insufficient(&mut self) {
        self.insufficient_evidence = true;
        self.answer = None;
        self.model_response = None;
    }

    fn answer_marker(&mut self, answer: Option<String>) {
        self.answer = answer;
    }
}

#[derive(Clone)]
pub struct QueryService {
    config: Config,
    repository: PathBuf,
    store: RuntimeStore,
    reading: ReadingService,
    model: Arc<dyn QueryModelClient>,
    runs: Arc<Mutex<HashMap<String, Arc<Mutex<RunState>>>>>,
}

impl QueryService {
    pub fn new(
        repository: impl Into<PathBuf>,
        config: Config,
        store: RuntimeStore,
        model: Arc<dyn QueryModelClient>,
    ) -> Result<Self, ConfigError> {
        if config.query_agent.framework != crate::config::QueryAgentFramework::GraphFlow {
            return Err(ConfigError::Invalid(
                "only the graph-flow Query Agent framework is supported".into(),
            ));
        }
        let repository: PathBuf = repository.into();
        Ok(Self {
            config,
            repository: repository.clone(),
            store: store.clone(),
            reading: ReadingService::new(repository.clone(), store.clone()),
            model,
            runs: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub async fn run(&self, request: QueryRequest) -> Result<QueryRunRecord, ConfigError> {
        let run_id = crate::ids::StableId::generate("query_")?
            .as_str()
            .to_string();
        let max_sensitivity =
            if request.max_sensitivity.rank() > self.config.sensitivity.max_searchable.rank() {
                request.max_sensitivity
            } else {
                self.config.sensitivity.max_searchable
            };
        let max_tool_calls = request
            .max_tool_calls
            .unwrap_or(self.config.query_agent.max_tool_calls)
            .min(self.config.query_agent.max_tool_calls)
            .max(1) as usize;
        let max_search_results = request
            .max_search_results
            .unwrap_or(self.config.query_agent.max_search_results)
            .min(self.config.query_agent.max_search_results)
            .max(1) as usize;
        let created_at = timestamp();
        let grant_id = crate::ids::StableId::generate("grant_")?
            .as_str()
            .to_string();
        let grants = [
            QueryTool::Search,
            QueryTool::ReadPage,
            QueryTool::ReadSource,
            QueryTool::ReadAssertion,
            QueryTool::InspectChunk,
            QueryTool::ExpandGraph,
            QueryTool::GetSessionContext,
        ]
        .into_iter()
        .filter(|tool| tool.enabled(&self.config))
        .map(|tool| {
            (
                tool.as_str().to_string(),
                ToolGrant {
                    grant_id: grant_id.clone(),
                    tool_name: tool.as_str().to_string(),
                    capability: tool.capability().to_string(),
                    authorization_mode: "internal_read_only".to_string(),
                    max_result_size_bytes: self.config.query_agent.result_size_bytes,
                    timeout_seconds: self.config.query_agent.tool_timeout_seconds,
                },
            )
        })
        .collect();
        let state = Arc::new(Mutex::new(RunState {
            run_id: run_id.clone(),
            grant_id: grant_id.clone(),
            session_id: request.session_id.clone(),
            query: request.query.clone(),
            max_sensitivity,
            evidence_bundle: Vec::new(),
            evidence_candidates: Vec::new(),
            attempted_retrieval: QueryAttemptedRetrieval {
                object_ids: Vec::new(),
                session_id: request.session_id.clone(),
            },
            tool_call_count: 0,
            max_tool_calls,
            max_search_results,
            max_output_tokens: request
                .max_output_tokens
                .unwrap_or(self.config.query_agent.max_output_tokens)
                .min(self.config.query_agent.max_output_tokens)
                .max(1),
            grants,
            state: "running".to_string(),
            error: None,
            citations: Vec::new(),
            insufficient_evidence: false,
            answer: None,
            created_at: created_at.clone(),
            completed_at: None,
            model_response: None,
            sufficient_evidence: false,
        }));
        self.runs
            .lock()
            .expect("query run lock")
            .insert(run_id.clone(), state.clone());
        self.store.save_query_run(&SaveQueryRunRecord {
            run_id: run_id.clone(),
            grant_id,
            session_id: request.session_id.clone(),
            query: request.query.clone(),
            state: "running".to_string(),
            answer_markdown: None,
            insufficient_evidence: false,
            citations: Vec::new(),
            evidence_bundle: Vec::new(),
            evidence_bundle_sha256: hash_bytes(b"[]"),
            attempted_retrieval: QueryAttemptedRetrieval {
                object_ids: Vec::new(),
                session_id: request.session_id.clone(),
            },
            token_usage: QueryTokenUsage {
                prompt_tokens: 0,
                completion_tokens: 0,
                total_tokens: 0,
            },
            error: None,
            created_at: created_at.clone(),
            completed_at: None,
        })?;
        let service = Arc::new(self.clone());
        let storage = Arc::new(SQLiteSessionStorage {
            store: self.store.clone(),
        });
        let graph = GraphBuilder::new("governed-query-agent")
            .add_task(Arc::new(RetrieveTask {
                service: service.clone(),
            }) as Arc<dyn Task>)
            .add_task(Arc::new(AnswerTask {
                service: service.clone(),
            }) as Arc<dyn Task>)
            .add_conditional_edge(
                RetrieveTask::service_id(),
                |context: &Context| {
                    context
                        .get::<bool>("sufficient_evidence")
                        .unwrap_or_default()
                },
                AnswerTask::service_id(),
                AnswerTask::service_id(),
            )
            .add_edge(AnswerTask::service_id(), AnswerTask::service_id())
            .with_task_timeout(std::time::Duration::from_secs(
                self.config.query_agent.tool_timeout_seconds.max(1),
            ))
            .with_max_execution_steps(self.config.query_agent.max_iterations.max(2) as usize)
            .build()
            .map_err(|error| ConfigError::Invalid(error.to_string()))?;
        let runner = FlowRunner::new(Arc::new(graph), storage.clone());
        let session = Session::new_from_task(run_id.clone(), RetrieveTask::service_id());
        session
            .context
            .set("run_id", run_id.clone())
            .map_err(|error| ConfigError::Invalid(error.to_string()))?;
        session
            .context
            .set("sufficient_evidence", false)
            .map_err(|error| ConfigError::Invalid(error.to_string()))?;
        storage
            .save(session)
            .await
            .map_err(|error| ConfigError::Invalid(error.to_string()))?;
        loop {
            let result = runner
                .run(&run_id)
                .await
                .map_err(|error| ConfigError::Invalid(error.to_string()))?;
            match result.status {
                ExecutionStatus::Completed | ExecutionStatus::WaitingForInput => break,
                ExecutionStatus::Paused { .. } => continue,
            }
        }
        let record = self.finish_run(&run_id)?;
        self.runs.lock().expect("query run lock").remove(&run_id);
        Ok(record)
    }

    pub async fn execute_tool_for_test(&self, tool: QueryTool, arguments: &str) -> ToolExecution {
        if !tool.enabled(&self.config) {
            return ToolExecution {
                state: "denied".to_string(),
                result: None,
                error: Some("tool is disabled".to_string()),
            };
        }
        match self
            .dispatch_tool(
                tool,
                arguments,
                self.config.sensitivity.max_searchable,
                self.config.query_agent.max_search_results.max(1) as usize,
                None,
            )
            .await
        {
            Ok(result) => ToolExecution {
                state: "success".to_string(),
                result: Some(result),
                error: None,
            },
            Err(error) => ToolExecution {
                state: "error".to_string(),
                result: None,
                error: Some(error.to_string()),
            },
        }
    }

    async fn dispatch_tool(
        &self,
        tool: QueryTool,
        arguments: &str,
        max_sensitivity: Sensitivity,
        max_search_results: usize,
        session_id: Option<String>,
    ) -> Result<Value, QueryError> {
        if arguments.contains("..") {
            return Err(QueryError::Other(anyhow::anyhow!(
                "path traversal rejected"
            )));
        }
        match tool {
            QueryTool::Search => {
                let mut query = SearchQuery::new(arguments, max_sensitivity);
                query.page_size = max_search_results;
                let results = self.store.search(&query)?;
                Ok(serde_json::to_value(results)?)
            }
            QueryTool::ReadPage => {
                let page = self.reading.page(arguments)?;
                if let Some(page) = page.as_ref()
                    && page.sensitivity.rank() < max_sensitivity.rank()
                {
                    return Err(QueryError::ToolDisabled);
                }
                if page.as_ref().is_some_and(|page| page.status != "active") {
                    return Err(QueryError::ToolDisabled);
                }
                Ok(serde_json::to_value(page)?)
            }
            QueryTool::ReadSource => {
                let source = self.reading.source(arguments)?;
                if let Some(source) = source.as_ref()
                    && source.sensitivity.rank() < max_sensitivity.rank()
                {
                    return Err(QueryError::ToolDisabled);
                }
                if source
                    .as_ref()
                    .is_some_and(|source| source.status != "active")
                {
                    return Err(QueryError::ToolDisabled);
                }
                Ok(serde_json::to_value(source)?)
            }
            QueryTool::ReadAssertion => {
                let assertion = self.reading.assertion(arguments)?;
                if let Some(assertion) = assertion.as_ref()
                    && assertion.sensitivity.rank() < max_sensitivity.rank()
                {
                    return Err(QueryError::ToolDisabled);
                }
                if assertion
                    .as_ref()
                    .is_some_and(|assertion| assertion.status != "active")
                {
                    return Err(QueryError::ToolDisabled);
                }
                Ok(serde_json::to_value(assertion)?)
            }
            QueryTool::InspectChunk => {
                let chunk = self.reading.chunk(arguments)?;
                Ok(serde_json::to_value(chunk)?)
            }
            QueryTool::ExpandGraph => {
                let mut request = GraphRequest::new(arguments, max_sensitivity);
                request.node_limit = GRAPH_NODE_LIMIT;
                let graph = build_graph(&self.store, &self.repository, &request)?;
                Ok(serde_json::to_value(graph)?)
            }
            QueryTool::GetSessionContext => {
                let Some(session_id) = session_id else {
                    return Ok(json!({"runs": []}));
                };
                let runs = self
                    .store
                    .list_query_runs_for_session(&session_id, MAX_SESSION_CONTEXT_RUNS)?;
                Ok(serde_json::to_value(runs)?)
            }
            QueryTool::WebFetch | QueryTool::ReadLocalFile | QueryTool::ReadUserUpload => {
                Err(QueryError::ToolDisabled)
            }
        }
    }
}

fn hash_bytes(content: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(content))
}

fn timestamp() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl QueryService {
    async fn execute_run_tool(
        self: &Arc<Self>,
        state: Arc<Mutex<RunState>>,
        tool: QueryTool,
        arguments: &str,
    ) -> Result<Value, QueryError> {
        let (
            session_id,
            max_sensitivity,
            max_search_results,
            grant,
            sequence_number,
            tool_limit_reached,
        ) = {
            let run = state.lock().expect("run state lock");
            (
                run.session_id.clone(),
                run.max_sensitivity,
                run.max_search_results,
                run.grants.get(tool.as_str()).cloned(),
                run.tool_call_count,
                run.tool_call_count >= run.max_tool_calls,
            )
        };
        let started = Instant::now();
        let input_sha256 = hash_bytes(arguments.as_bytes());
        let invocation_id = crate::ids::StableId::generate("qti_")?.as_str().to_string();
        let result;
        let invocation_state;
        let error;
        if !tool.enabled(&self.config) || grant.is_none() {
            result = None;
            invocation_state = "denied".to_string();
            error = Some("tool is disabled".to_string());
        } else if tool_limit_reached {
            result = None;
            invocation_state = "limit_exceeded".to_string();
            error = Some("tool call limit reached".to_string());
        } else {
            {
                let mut run = state.lock().expect("run state lock");
                run.tool_call_count += 1;
            }
            match self
                .call_dispatch_with_timeout(
                    tool,
                    arguments,
                    max_sensitivity,
                    max_search_results,
                    session_id.clone(),
                )
                .await
            {
                Ok(value)
                    if serde_json::to_vec(&value).unwrap_or_default().len()
                        > self.config.query_agent.result_size_bytes as usize =>
                {
                    result = None;
                    invocation_state = "limit_exceeded".to_string();
                    error = Some("tool result exceeds configured size".to_string());
                }
                Ok(value) => {
                    result = Some(value.clone());
                    invocation_state = "success".to_string();
                    error = None;
                }
                Err(tool_error) => {
                    result = None;
                    invocation_state = if matches!(tool_error, QueryError::ToolLimitReached) {
                        "limit_exceeded".to_string()
                    } else if matches!(tool_error, QueryError::ToolTimeout) {
                        "timeout_exceeded".to_string()
                    } else {
                        "error".to_string()
                    };
                    error = Some(tool_error.to_string());
                }
            }
        }
        let invocation = QueryToolInvocation {
            invocation_id,
            run_id: state.lock().expect("run state lock").run_id.clone(),
            sequence_number,
            tool_name: tool.as_str().to_string(),
            grant_id: grant
                .as_ref()
                .map(|grant| grant.grant_id.clone())
                .unwrap_or_default(),
            authorization_mode: grant
                .as_ref()
                .map(|grant| grant.authorization_mode.clone())
                .unwrap_or_default(),
            capability: tool.capability().to_string(),
            state: invocation_state.clone(),
            argument_summary: serde_json::to_string(&json!({
                "arguments": arguments.chars().take(256).collect::<String>(),
                "scope": {
                    "repository_root": self.repository,
                    "max_sensitivity": max_sensitivity.as_str(),
                    "lifecycle_statuses": ["active"],
                },
            }))
            .unwrap_or_else(|_| arguments.chars().take(256).collect()),
            result_sha256: hash_bytes(
                serde_json::to_string(&result)
                    .unwrap_or_default()
                    .as_bytes(),
            ),
            result_size_bytes: serde_json::to_vec(&result).unwrap_or_default().len(),
            duration_ms: started.elapsed().as_millis(),
            error: error.clone(),
            audited_at: timestamp(),
        };
        self.store
            .append_query_tool_invocation(&invocation)
            .map_err(QueryError::Repository)?;
        let mut run = state.lock().expect("run state lock");
        if invocation_state == "success" {
            if let Some(value) = &result {
                let evidence_id = run.evidence_bundle.len() + 1;
                run.evidence_bundle.push(json!({
                    "evidence_id": evidence_id,
                    "tool_name": tool.as_str(),
                    "invocation_id": invocation.invocation_id,
                    "grant_id": invocation.grant_id,
                    "input_sha256": input_sha256,
                    "result": value,
                    "result_sha256": invocation.result_sha256,
                    "added_at": invocation.audited_at,
                }));
                if run.evidence_bundle.len()
                    > self.config.query_agent.evidence_bundle_max_records as usize
                {
                    run.state = "limit_exceeded".to_string();
                    run.error = Some("Evidence Bundle record limit reached".to_string());
                    return Err(QueryError::ResultTooLarge);
                }
            }
            Ok(result.expect("successful tool result"))
        } else {
            if run.state == "running" {
                run.state = if invocation_state == "denied" {
                    "tool_denied".to_string()
                } else if invocation_state == "timeout_exceeded" {
                    "timeout_exceeded".to_string()
                } else {
                    "limit_exceeded".to_string()
                };
                run.error = error;
            }
            Err(QueryError::Other(anyhow::anyhow!(invocation_state.clone())))
        }
    }

    async fn call_dispatch_with_timeout(
        &self,
        tool: QueryTool,
        arguments: &str,
        max_sensitivity: Sensitivity,
        max_search_results: usize,
        session_id: Option<String>,
    ) -> Result<Value, QueryError> {
        match tokio::time::timeout(
            std::time::Duration::from_secs(self.config.query_agent.tool_timeout_seconds.max(1)),
            self.dispatch_tool(
                tool,
                arguments,
                max_sensitivity,
                max_search_results,
                session_id,
            ),
        )
        .await
        {
            Ok(result) => result,
            Err(_) => Err(QueryError::ToolTimeout),
        }
    }

    async fn retrieve(self: Arc<Self>, state: &Arc<Mutex<RunState>>) -> Result<(), QueryError> {
        let arguments = {
            let run = state.lock().expect("run state lock");
            run.query.clone()
        };
        if self.config.tools.get_session_context.enabled
            && state.lock().expect("run state lock").session_id.is_some()
            && self
                .execute_run_tool(state.clone(), QueryTool::GetSessionContext, "")
                .await
                .is_err()
        {
            return Ok(());
        }
        let Ok(search_value) = self
            .execute_run_tool(state.clone(), QueryTool::Search, &arguments)
            .await
        else {
            return Ok(());
        };
        let search_results: crate::search::SearchResults = serde_json::from_value(search_value)?;
        let mut object_ids = BTreeSet::new();
        let mut candidate_keys = BTreeSet::new();
        for group in &search_results.groups {
            object_ids.insert(group.group_id.clone());
            for hit in &group.hits {
                object_ids.insert(hit.object_id.clone());
            }
        }
        let mut candidate_assertions: Vec<(String, Option<String>, Vec<String>)> = Vec::new();
        for hit in search_results.groups.iter().flat_map(|group| &group.hits) {
            if let Some(assertion_id) = &hit.assertion_id {
                if let Ok(assertion_value) = self
                    .execute_run_tool(state.clone(), QueryTool::ReadAssertion, assertion_id)
                    .await
                {
                    candidate_assertions.push((
                        assertion_value["assertion_id"]
                            .as_str()
                            .unwrap_or(assertion_id)
                            .to_string(),
                        assertion_value["source_id"].as_str().map(String::from),
                        assertion_value["citations"]
                            .as_array()
                            .map(|citations| {
                                citations
                                    .iter()
                                    .filter_map(|citation| {
                                        citation["chunk_id"].as_str().map(String::from)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    ));
                }
            }
        }
        for group in &search_results.groups {
            let Some(page_id) = &group.page_id else {
                continue;
            };
            if let Ok(page_value) = self
                .execute_run_tool(state.clone(), QueryTool::ReadPage, page_id)
                .await
            {
                for assertion in page_value["assertions"]
                    .as_array()
                    .unwrap_or(&Vec::new())
                    .iter()
                {
                    candidate_assertions.push((
                        assertion["assertion_id"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                        assertion["source_id"].as_str().map(String::from),
                        assertion["citations"]
                            .as_array()
                            .map(|citations| {
                                citations
                                    .iter()
                                    .filter_map(|citation| {
                                        citation["chunk_id"].as_str().map(String::from)
                                    })
                                    .collect()
                            })
                            .unwrap_or_default(),
                    ));
                }
            }
        }
        if candidate_assertions.is_empty()
            && search_results.groups.is_empty()
            && self.config.tools.expand_graph.enabled
            && {
                let run = state.lock().expect("run state lock");
                run.tool_call_count < run.max_tool_calls
            }
        {
            let session_id = {
                let run = state.lock().expect("run state lock");
                run.session_id.clone()
            };
            if let Some(session_id) = session_id {
                let previous = self.store.list_query_runs_for_session(&session_id, 1)?;
                if let Some(previous_citation) = previous
                    .first()
                    .and_then(|run| run.citations.first())
                    .map(|citation| citation.assertion_id.clone())
                {
                    let _ = self
                        .execute_run_tool(state.clone(), QueryTool::ExpandGraph, &previous_citation)
                        .await;
                }
            }
        }
        for (assertion_id, source_id, evidence_chunk_ids) in candidate_assertions {
            if assertion_id.is_empty() {
                continue;
            }
            for chunk_id in &evidence_chunk_ids {
                if candidate_keys.insert((assertion_id.clone(), chunk_id.clone())) {
                    let value = self
                        .execute_run_tool(state.clone(), QueryTool::InspectChunk, chunk_id)
                        .await;
                    let Ok(chunk_value) = value else {
                        return Ok(());
                    };
                    let Some(chunk_set_id) = chunk_value["chunk_set_id"].as_str() else {
                        continue;
                    };
                    let Some(chunk_sha256) = chunk_value["content_sha256"].as_str() else {
                        continue;
                    };
                    let Some(original_raw_id) = chunk_value["original_raw_id"].as_str() else {
                        continue;
                    };
                    let Some(text) = chunk_value["text"].as_str() else {
                        continue;
                    };
                    let mut run = state.lock().expect("run state lock");
                    let evidence_id = run.evidence_candidates.len() + 1;
                    run.evidence_candidates.push(EvidenceCandidate {
                        evidence_id,
                        assertion_id: assertion_id.clone(),
                        chunk_id: chunk_id.clone(),
                        chunk_set_id: chunk_set_id.to_string(),
                        chunk_sha256: chunk_sha256.to_string(),
                        source_id: source_id.clone().unwrap_or_default(),
                        original_raw_id: original_raw_id.to_string(),
                        text: text.to_string(),
                    });
                }
            }
        }
        let mut run = state.lock().expect("run state lock");
        run.attempted_retrieval.object_ids = object_ids.into_iter().collect();
        run.sufficient_evidence = !run.evidence_candidates.is_empty();
        Ok(())
    }

    async fn answer(self: Arc<Self>, state: &Arc<Mutex<RunState>>) -> Result<(), QueryError> {
        let sufficient = state.lock().expect("run state lock").sufficient_evidence;
        if !sufficient {
            let mut run = state.lock().expect("run state lock");
            run.state = "answered".to_string();
            run.completed_at_marker();
            return Ok(());
        }
        let (prompt, max_output_tokens) = {
            let run = state.lock().expect("run state lock");
            let candidates = run
                .evidence_candidates
                .iter()
                .map(|candidate| {
                    json!({
                        "citation_id": candidate.evidence_id,
                        "assertion_id": candidate.assertion_id,
                        "chunk_id": candidate.chunk_id,
                        "text": candidate.text,
                    })
                })
                .collect::<Vec<_>>();
            let prompt = format!(
                "Answer the question using only the evidence. Return JSON with answer_markdown, citation_ids, and usage. If evidence does not support an answer, use an empty answer and no citations.\nQuestion: {}\nEvidence: {}",
                run.query,
                serde_json::to_string(&candidates)?
            );
            (prompt, run.max_output_tokens)
        };
        let response = self.model.complete(&prompt, max_output_tokens).await?;
        let citations = self.validate_citations(state, &response.citation_ids)?;
        let mut run = state.lock().expect("run state lock");
        if response.answer_markdown.trim().is_empty() || citations.is_empty() {
            run.state = "answered".to_string();
            run.insufficient();
        } else {
            run.state = "answered".to_string();
            run.model_response = Some(response);
        }
        run.citations = citations;
        run.completed_at_marker();
        Ok(())
    }

    fn validate_citations(
        &self,
        state: &Arc<Mutex<RunState>>,
        requested: &[usize],
    ) -> Result<Vec<QueryCitation>, QueryError> {
        let candidates = {
            let run = state.lock().expect("run state lock");
            run.evidence_candidates.clone()
        };
        let mut citations = Vec::new();
        for citation_id in requested {
            let Some(candidate) = candidates
                .iter()
                .find(|candidate| candidate.evidence_id == *citation_id)
            else {
                let mut run = state.lock().expect("run state lock");
                run.state = "citation_validation_failed".to_string();
                run.error = Some(format!(
                    "citation {citation_id} is outside the Evidence Bundle"
                ));
                return Err(QueryError::CitationOutsideBundle(*citation_id));
            };
            if let Err(error) = self.store.validate_citations(&[CitationReference {
                chunk_set_id: candidate.chunk_set_id.clone(),
                chunk_id: candidate.chunk_id.clone(),
                content_sha256: candidate.chunk_sha256.clone(),
            }]) {
                let mut run = state.lock().expect("run state lock");
                run.state = "citation_validation_failed".to_string();
                run.error = Some(error.to_string());
                return Err(QueryError::CitationValidation(error));
            }
            citations.push(QueryCitation {
                citation_id: *citation_id,
                assertion_id: candidate.assertion_id.clone(),
                chunk_id: candidate.chunk_id.clone(),
                chunk_set_id: candidate.chunk_set_id.clone(),
                chunk_sha256: candidate.chunk_sha256.clone(),
                source_id: candidate.source_id.clone(),
                original_raw_id: candidate.original_raw_id.clone(),
            });
        }
        Ok(citations)
    }

    fn finish_run(&self, run_id: &str) -> Result<QueryRunRecord, ConfigError> {
        let runs = self.runs.lock().expect("query run lock");
        let state = runs
            .get(run_id)
            .ok_or_else(|| ConfigError::Invalid("query run state is missing".into()))?;
        let mut run = state.lock().expect("run state lock");
        if run.state == "running" {
            run.state = "failed".to_string();
            run.error = Some("query run did not finish".to_string());
            run.completed_at_marker();
        }
        let model_response = run.model_response.clone();
        let insufficient = run.state == "answered"
            && (model_response.is_none()
                || model_response
                    .as_ref()
                    .is_some_and(|response| response.answer_markdown.trim().is_empty()));
        run.insufficient_evidence = insufficient;
        if insufficient {
            run.citations.clear();
            run.answer_marker(None);
            run.model_response = None;
        } else if run.state == "answered" {
            run.answer_marker(
                model_response
                    .as_ref()
                    .map(|response| response.answer_markdown.clone()),
            );
        } else {
            run.answer_marker(None);
        }
        let usage = model_response
            .as_ref()
            .map(|response| response.usage.clone())
            .unwrap_or(QueryTokenUsage {
                prompt_tokens: 0,
                completion_tokens: 0,
                total_tokens: 0,
            });
        let tool_invocations = self
            .store
            .get_query_run(run_id)?
            .map(|record| record.tool_invocations)
            .unwrap_or_default();
        let save = SaveQueryRunRecord {
            run_id: run.run_id.clone(),
            grant_id: run.grant_id.clone(),
            session_id: run.session_id.clone(),
            query: run.query.clone(),
            state: run.state.clone(),
            answer_markdown: run.answer.clone(),
            insufficient_evidence: run.insufficient_evidence,
            citations: run.citations.clone(),
            evidence_bundle: run.evidence_bundle.clone(),
            evidence_bundle_sha256: hash_bytes(
                serde_json::to_vec(&run.evidence_bundle)
                    .map_err(|error| ConfigError::Invalid(error.to_string()))?
                    .as_slice(),
            ),
            attempted_retrieval: run.attempted_retrieval.clone(),
            token_usage: usage.clone(),
            error: run.error.clone(),
            created_at: run.created_at.clone(),
            completed_at: run.completed_at.clone(),
        };
        self.store.save_query_run(&save)?;
        Ok(QueryRunRecord {
            grant_id: save.grant_id.clone(),
            tool_invocations,
            ..QueryRunRecord {
                run_id: save.run_id,
                grant_id: save.grant_id,
                session_id: save.session_id,
                query: save.query,
                state: save.state,
                answer_markdown: save.answer_markdown,
                insufficient_evidence: save.insufficient_evidence,
                citations: save.citations,
                evidence_bundle: save.evidence_bundle,
                evidence_bundle_sha256: save.evidence_bundle_sha256,
                attempted_retrieval: save.attempted_retrieval,
                token_usage: usage,
                error: save.error,
                created_at: save.created_at,
                completed_at: save.completed_at,
                tool_invocations: Vec::new(),
            }
        })
    }
}

#[async_trait]
impl Task for RetrieveTask {
    fn id(&self) -> &str {
        Self::service_id()
    }

    async fn run(&self, context: Context) -> graph_flow::Result<TaskResult> {
        let run_id: String = context.get("run_id").unwrap_or_default();
        let state = self
            .service
            .runs
            .lock()
            .expect("query run lock")
            .get(&run_id)
            .cloned()
            .ok_or_else(|| {
                graph_flow::GraphError::TaskExecutionFailed("run state missing".into())
            })?;
        let outcome = self.service.clone().retrieve(&state).await;
        match outcome {
            Ok(()) => {
                let sufficient = state.lock().expect("run state lock").sufficient_evidence;
                context.set("sufficient_evidence", sufficient)?;
                Ok(TaskResult::new(None, NextAction::Continue))
            }
            Err(error) => {
                let current_state = state.lock().expect("run state lock").state.clone();
                if current_state == "running" {
                    Err(graph_flow::GraphError::TaskExecutionFailed(
                        error.to_string(),
                    ))
                } else {
                    Ok(TaskResult::new(None, NextAction::End))
                }
            }
        }
    }
}

#[async_trait]
impl Task for AnswerTask {
    fn id(&self) -> &str {
        Self::service_id()
    }

    async fn run(&self, context: Context) -> graph_flow::Result<TaskResult> {
        let run_id: String = context.get("run_id").unwrap_or_default();
        let state = self
            .service
            .runs
            .lock()
            .expect("query run lock")
            .get(&run_id)
            .cloned()
            .ok_or_else(|| {
                graph_flow::GraphError::TaskExecutionFailed("run state missing".into())
            })?;
        let current_state = state.lock().expect("run state lock").state.clone();
        if current_state != "running" {
            return Ok(TaskResult::new(None, NextAction::End));
        }
        match self.service.clone().answer(&state).await {
            Ok(()) => Ok(TaskResult::new(None, NextAction::End)),
            Err(QueryError::CitationOutsideBundle(_)) => Ok(TaskResult::new(None, NextAction::End)),
            Err(QueryError::CitationValidation(_)) => Ok(TaskResult::new(None, NextAction::End)),
            Err(error) => Err(graph_flow::GraphError::TaskExecutionFailed(
                error.to_string(),
            )),
        }
    }
}

use std::{net::SocketAddr, path::Path, path::PathBuf};

use serde::{Deserialize, Serialize, de::Deserializer};
use url::Url;

use crate::repo::ConfigError;

pub const APPLICATION_SCHEMA_VERSION: i32 = 1;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema_version: i32,
    pub runtime: RuntimeConfig,
    pub model: ModelConfig,
    pub tasks: TasksConfig,
    pub sensitivity: SensitivityConfig,
    pub git_sync: SyncConfig,
    pub webdav: WebDavConfig,
    pub query_agent: QueryAgentConfig,
    pub tools: ToolsConfig,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeConfig {
    pub home: PathBuf,
    pub daemon_id: String,
    pub api_bind: LoopbackSocketAddr,
    pub bearer_token_env: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelConfig {
    pub endpoint: String,
    pub api_key_env: Option<String>,
    pub ingestion_model: String,
    pub query_model: String,
    pub timeout_seconds: u64,
    pub max_output_tokens: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TasksConfig {
    pub stability_checks: u32,
    pub stability_interval_seconds: u64,
    pub max_attempts: u32,
    pub backoff_base_seconds: u64,
    pub backoff_max_seconds: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Sensitivity {
    #[default]
    LocalOnly,
    Private,
    Public,
}

impl Sensitivity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Sensitivity::LocalOnly => "local-only",
            Sensitivity::Private => "private",
            Sensitivity::Public => "public",
        }
    }

    /// Reads a sensitivity level from its controlled name.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "local-only" => Some(Sensitivity::LocalOnly),
            "private" => Some(Sensitivity::Private),
            "public" => Some(Sensitivity::Public),
            _ => None,
        }
    }

    /// The sensitivity order, from the most sensitive class to the least sensitive one.
    pub fn rank(&self) -> u8 {
        match self {
            Sensitivity::LocalOnly => 0,
            Sensitivity::Private => 1,
            Sensitivity::Public => 2,
        }
    }

    /// Narrows a requested class to the ceiling that the configured policy allows.
    pub fn narrowed_to(self, ceiling: Sensitivity) -> Sensitivity {
        if self.rank() >= ceiling.rank() {
            self
        } else {
            ceiling
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SensitivityConfig {
    pub default: Sensitivity,
    pub model_dispatch: Vec<Sensitivity>,
    pub intercept_patterns: Vec<String>,
    /// The most sensitive content that local search may return by default.
    #[serde(default = "default_max_searchable")]
    pub max_searchable: Sensitivity,
}

fn default_max_searchable() -> Sensitivity {
    Sensitivity::LocalOnly
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GitSyncStrategy {
    FastForward,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncConfig {
    pub enabled: bool,
    pub remote: String,
    pub interval_seconds: u64,
    pub auto_push: bool,
    pub strategy: GitSyncStrategy,
    pub author_name: String,
    pub author_email: String,
    pub committer_name: String,
    pub committer_email: String,
    #[serde(default = "default_sync_branch")]
    pub branch: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WebDavConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub username_env: String,
    pub password_env: String,
    pub sync_original_raw: bool,
    #[serde(default = "default_max_download_bytes")]
    pub max_download_bytes: u64,
}

fn default_sync_branch() -> String {
    "main".to_string()
}

const DEFAULT_MAX_DOWNLOAD_BYTES: u64 = 256 * 1024 * 1024;

fn default_max_download_bytes() -> u64 {
    DEFAULT_MAX_DOWNLOAD_BYTES
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryAgentConfig {
    pub framework: QueryAgentFramework,
    pub max_iterations: u32,
    pub tool_timeout_seconds: u64,
    pub evidence_bundle_max_records: u32,
    #[serde(default = "default_query_max_tool_calls")]
    pub max_tool_calls: u32,
    #[serde(default = "default_query_max_search_results")]
    pub max_search_results: u32,
    #[serde(default = "default_query_result_size_bytes")]
    pub result_size_bytes: u32,
    #[serde(default = "default_query_max_output_tokens")]
    pub max_output_tokens: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct LoopbackSocketAddr(SocketAddr);

impl LoopbackSocketAddr {
    pub fn get(&self) -> SocketAddr {
        self.0
    }
}

impl<'de> Deserialize<'de> for LoopbackSocketAddr {
    fn deserialize<DeserializerT>(deserializer: DeserializerT) -> Result<Self, DeserializerT::Error>
    where
        DeserializerT: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        let address = raw
            .parse::<SocketAddr>()
            .map_err(serde::de::Error::custom)?;
        if !address.ip().is_loopback() {
            return Err(serde::de::Error::custom(
                "API address must be loopback-only",
            ));
        }
        Ok(Self(address))
    }
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QueryAgentFramework {
    #[serde(rename = "graph-flow")]
    GraphFlow,
}

fn default_query_max_tool_calls() -> u32 {
    16
}

fn default_query_max_search_results() -> u32 {
    20
}

fn default_query_result_size_bytes() -> u32 {
    65_536
}

fn default_query_max_output_tokens() -> u32 {
    2_048
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolsConfig {
    pub search: ToolConfig,
    pub read_page: ToolConfig,
    pub read_source: ToolConfig,
    pub read_assertion: ToolConfig,
    pub inspect_chunk: ToolConfig,
    pub expand_graph: ToolConfig,
    pub get_session_context: ToolConfig,
    pub web_fetch: ToolConfig,
    pub read_local_file: ToolConfig,
    pub read_user_upload: ToolConfig,
}

impl Config {
    pub fn load(repository: &Path) -> Result<Self, ConfigError> {
        let path = repository.join("llmcorpus.toml");
        let raw =
            std::fs::read_to_string(&path).map_err(|source| ConfigError::Load { path, source })?;
        let raw_value =
            toml::from_str::<toml::Value>(&raw).map_err(|source| ConfigError::Parse { source })?;
        let found = raw_value
            .get("schema_version")
            .and_then(toml::Value::as_integer)
            .ok_or(ConfigError::Invalid("schema_version is required".into()))?;
        if found != i64::from(APPLICATION_SCHEMA_VERSION) {
            return Err(ConfigError::IncompatibleSchema {
                found: found
                    .try_into()
                    .map_err(|_| ConfigError::Invalid("schema_version is invalid".into()))?,
                expected: APPLICATION_SCHEMA_VERSION,
            });
        }
        let config =
            toml::from_str::<Config>(&raw).map_err(|source| ConfigError::Parse { source })?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.schema_version != APPLICATION_SCHEMA_VERSION {
            return Err(ConfigError::IncompatibleSchema {
                found: self.schema_version,
                expected: APPLICATION_SCHEMA_VERSION,
            });
        }

        if !self.runtime.home.is_absolute() {
            return Err(ConfigError::Invalid("runtime.home must be absolute".into()));
        }
        if self.runtime.daemon_id.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "runtime.daemon_id must not be empty".into(),
            ));
        }
        if !is_valid_env_name(&self.runtime.bearer_token_env) {
            return Err(ConfigError::Invalid(
                "runtime.bearer_token_env is invalid".into(),
            ));
        }

        validate_model_endpoint(&self.model.endpoint)?;
        if self.model.ingestion_model.trim().is_empty() || self.model.query_model.trim().is_empty()
        {
            return Err(ConfigError::Invalid("model names must not be empty".into()));
        }
        if self.model.timeout_seconds == 0 || self.model.max_output_tokens == 0 {
            return Err(ConfigError::Invalid("model limits must be positive".into()));
        }
        if let Some(env) = &self.model.api_key_env
            && !is_valid_env_name(env)
        {
            return Err(ConfigError::Invalid("model.api_key_env is invalid".into()));
        }

        if self.tasks.stability_checks == 0
            || self.tasks.stability_interval_seconds == 0
            || self.tasks.max_attempts == 0
            || self.tasks.backoff_base_seconds == 0
            || self.tasks.backoff_max_seconds == 0
        {
            return Err(ConfigError::Invalid("task limits must be positive".into()));
        }
        if self.tasks.backoff_base_seconds > self.tasks.backoff_max_seconds {
            return Err(ConfigError::Invalid(
                "task backoff base must not exceed maximum".into(),
            ));
        }
        if self
            .sensitivity
            .intercept_patterns
            .iter()
            .any(|pattern| pattern.trim().is_empty())
        {
            return Err(ConfigError::Invalid(
                "sensitivity.intercept_patterns must not contain empty values".into(),
            ));
        }

        if self.git_sync.enabled {
            if self.git_sync.remote.trim().is_empty() {
                return Err(ConfigError::Invalid(
                    "git_sync.remote must not be empty".into(),
                ));
            }
            if self.git_sync.interval_seconds == 0 {
                return Err(ConfigError::Invalid(
                    "git_sync.interval_seconds must be positive".into(),
                ));
            }
        }
        if self.git_sync.auto_push {
            return Err(ConfigError::Invalid(
                "git_sync must not push automatically".into(),
            ));
        }
        if self.git_sync.author_name.trim().is_empty()
            || !self.git_sync.author_email.contains('@')
            || self.git_sync.committer_name.trim().is_empty()
            || !self.git_sync.committer_email.contains('@')
        {
            return Err(ConfigError::Invalid(
                "git_sync daemon author identity is invalid".into(),
            ));
        }
        if self.git_sync.branch.trim().is_empty() {
            return Err(ConfigError::Invalid(
                "git_sync.branch must not be empty".into(),
            ));
        }

        if self.webdav.enabled {
            let endpoint = Url::parse(&self.webdav.endpoint)
                .map_err(|_| ConfigError::Invalid("webdav.endpoint must be a valid URL".into()))?;
            if endpoint.scheme() != "http" && endpoint.scheme() != "https" {
                return Err(ConfigError::Invalid(
                    "webdav.endpoint must be HTTP(S)".into(),
                ));
            }
            if !is_valid_env_name(&self.webdav.username_env)
                || !is_valid_env_name(&self.webdav.password_env)
            {
                return Err(ConfigError::Invalid(
                    "webdav credential names are invalid".into(),
                ));
            }
            if self.webdav.max_download_bytes == 0 {
                return Err(ConfigError::Invalid(
                    "webdav.max_download_bytes must be positive".into(),
                ));
            }
        }

        if self.query_agent.max_iterations == 0
            || self.query_agent.tool_timeout_seconds == 0
            || self.query_agent.evidence_bundle_max_records == 0
        {
            return Err(ConfigError::Invalid(
                "query agent limits must be positive".into(),
            ));
        }

        let future_tools = [
            &self.tools.web_fetch,
            &self.tools.read_local_file,
            &self.tools.read_user_upload,
        ];
        if future_tools.iter().any(|tool| tool.enabled) {
            return Err(ConfigError::Invalid(
                "web_fetch, read_local_file, and read_user_upload must be disabled in MVP".into(),
            ));
        }
        Ok(())
    }
}

fn is_valid_env_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .next()
            .is_some_and(|char| char.is_ascii_alphabetic() || char == '_')
        && name
            .chars()
            .all(|char| char.is_ascii_alphanumeric() || char == '_')
}

/// The local OpenAI-compatible endpoint that a new Knowledge Base uses by default.
pub const DEFAULT_MODEL_ENDPOINT: &str = "http://127.0.0.1:11434/v1";

/// Refuses a model endpoint that is not a local OpenAI-compatible HTTP endpoint.
pub fn validate_model_endpoint(endpoint: &str) -> Result<(), ConfigError> {
    let endpoint = Url::parse(endpoint)
        .map_err(|_| ConfigError::Invalid("model.endpoint must be a valid URL".into()))?;
    let local_host = matches!(
        endpoint.host_str(),
        Some("127.0.0.1") | Some("localhost") | Some("::1")
    );
    if endpoint.scheme() != "http" || !local_host {
        return Err(ConfigError::Invalid("model.endpoint must be local".into()));
    }
    Ok(())
}

/// Renders the default configuration of a new Knowledge Base.
pub(crate) fn render_default_config(runtime_home: &str, model_endpoint: Option<&str>) -> String {
    let rendered = DEFAULT_CONFIG_TEMPLATE.replace("{RUNTIME_HOME}", runtime_home);
    match model_endpoint {
        Some(endpoint) => rendered.replace(
            &format!("endpoint = \"{DEFAULT_MODEL_ENDPOINT}\""),
            &format!("endpoint = \"{endpoint}\""),
        ),
        None => rendered,
    }
}

pub(crate) const DEFAULT_CONFIG_TEMPLATE: &str = r#"schema_version = 1

[runtime]
home = "{RUNTIME_HOME}"
daemon_id = "default"
api_bind = "127.0.0.1:7430"
bearer_token_env = "LLMCORPUS_TOKEN"

[model]
endpoint = "http://127.0.0.1:11434/v1"
api_key_env = "LLMCORPUS_MODEL_KEY"
ingestion_model = "local-model"
query_model = "local-model"
timeout_seconds = 120
max_output_tokens = 8192

[tasks]
stability_checks = 2
stability_interval_seconds = 2
max_attempts = 5
backoff_base_seconds = 2
backoff_max_seconds = 300

[sensitivity]
default = "local-only"
model_dispatch = ["local-only", "private", "public"]
intercept_patterns = ["secret", "token", "credential", "private-path"]
max_searchable = "local-only"

[git_sync]
enabled = false
remote = "origin"
interval_seconds = 900
auto_push = false
strategy = "fast_forward"
author_name = "LLMCorpus Daemon"
author_email = "daemon@local"
committer_name = "LLMCorpus Daemon"
committer_email = "daemon@local"
branch = "main"

[webdav]
enabled = false
endpoint = "https://webdav.example/llmcorpus"
username_env = "LLMCORPUS_WEBDAV_USER"
password_env = "LLMCORPUS_WEBDAV_PASSWORD"
sync_original_raw = true
max_download_bytes = 268435456

[query_agent]
framework = "graph-flow"
max_iterations = 8
tool_timeout_seconds = 10
evidence_bundle_max_records = 100
max_tool_calls = 16
max_search_results = 20
result_size_bytes = 65536
max_output_tokens = 2048

[tools.search]
enabled = true
[tools.read_page]
enabled = true
[tools.read_source]
enabled = true
[tools.read_assertion]
enabled = true
[tools.inspect_chunk]
enabled = true
[tools.expand_graph]
enabled = true
[tools.get_session_context]
enabled = true
[tools.web_fetch]
enabled = false
[tools.read_local_file]
enabled = false
[tools.read_user_upload]
enabled = false
"#;

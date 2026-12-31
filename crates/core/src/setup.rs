//! Setup helpers that let the daemon create and open a Knowledge Base.
//!
//! The daemon owns a device-local state tree. The Knowledge Base runtime homes and the
//! daemon state live under the same root, but the daemon state is separate from every
//! runtime home so that an unbound daemon still has a home of its own.

use std::{
    path::{Component, Path, PathBuf},
    process::Command,
};

use sha2::{Digest, Sha256};

use crate::{
    config::Config,
    repo::{ConfigError, initialize_repository_with_model, other_error},
    runtime::RuntimeStore,
};

/// The directory that holds the daemon state inside the state root.
pub const DAEMON_STATE_DIRECTORY: &str = "daemon";

/// The directory that holds the Knowledge Base runtime homes inside the state root.
pub const RUNTIME_HOME_DIRECTORY: &str = "runtimes";

/// The file that records the bound Knowledge Base.
pub const BINDING_FILE: &str = "binding.json";

/// The file that holds the setup token of an unbound daemon.
pub const SETUP_TOKEN_FILE: &str = "setup-token";

/// The default state root relative to the user home directory.
pub const DEFAULT_STATE_ROOT: &str = ".local/state/llmcorpus";

/// Expands a leading `~` into the user home directory.
pub fn expand_home(path: &Path) -> Result<PathBuf, ConfigError> {
    let Some(first) = path.components().next() else {
        return Err(ConfigError::Invalid("path is empty".into()));
    };
    if first != Component::Normal("~".as_ref()) {
        return Ok(path.to_path_buf());
    }
    let home = std::env::var("HOME").map_err(|_| ConfigError::Invalid("HOME is not set".into()))?;
    let tail = path.components().skip(1).collect::<PathBuf>();
    Ok(PathBuf::from(home).join(tail))
}

/// Returns the device-local state root of LLMCorpus.
pub fn state_root() -> Result<PathBuf, ConfigError> {
    let home = std::env::var("HOME").map_err(|_| ConfigError::Invalid("HOME is not set".into()))?;
    Ok(PathBuf::from(home).join(DEFAULT_STATE_ROOT))
}

/// Returns the daemon state directory, which holds the binding pointer and setup token.
pub fn daemon_state_root() -> Result<PathBuf, ConfigError> {
    Ok(state_root()?.join(DAEMON_STATE_DIRECTORY))
}

/// Returns the directory that holds the Knowledge Base runtime homes.
pub fn runtime_root() -> Result<PathBuf, ConfigError> {
    Ok(state_root()?.join(RUNTIME_HOME_DIRECTORY))
}

/// Derives the default runtime home of a Knowledge Base from its repository path.
///
/// Two Knowledge Bases that shared one runtime home would share one SQLite index, one API
/// token, and one device identity, so the default carries a digest of the repository path.
pub fn default_runtime_home(repository: &Path) -> Result<PathBuf, ConfigError> {
    Ok(default_runtime_home_in(&runtime_root()?, repository))
}

/// Derives the default runtime home of a Knowledge Base inside a given runtime root.
pub fn default_runtime_home_in(runtime_root: &Path, repository: &Path) -> PathBuf {
    let canonical = canonical_repository(repository);
    let name = canonical
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "knowledge".to_string());
    let digest = sha256_hex(canonical.to_string_lossy().as_bytes());
    runtime_root.join(format!("{name}-{}", &digest[..8]))
}

/// Returns the file that records the bound Knowledge Base.
pub fn binding_pointer_path() -> Result<PathBuf, ConfigError> {
    Ok(binding_pointer_path_in(&daemon_state_root()?))
}

/// Returns the binding pointer file of a daemon state directory.
pub fn binding_pointer_path_in(daemon_state: &Path) -> PathBuf {
    daemon_state.join(BINDING_FILE)
}

/// Reads the bound Knowledge Base path, if the daemon is bound.
pub fn read_binding() -> Result<Option<PathBuf>, ConfigError> {
    read_binding_in(&daemon_state_root()?)
}

/// Reads the bound Knowledge Base path of a daemon state directory.
pub fn read_binding_in(daemon_state: &Path) -> Result<Option<PathBuf>, ConfigError> {
    let path = binding_pointer_path_in(daemon_state);
    if !path.exists() {
        return Ok(None);
    }
    let raw =
        std::fs::read_to_string(&path).map_err(|source| ConfigError::Load { path, source })?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|_| ConfigError::Invalid("the binding pointer is malformed".into()))?;
    let repository = value
        .get("repository")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|repository| !repository.is_empty())
        .ok_or_else(|| ConfigError::Invalid("the binding pointer has no repository".into()))?;
    Ok(Some(PathBuf::from(repository)))
}

/// Records the bound Knowledge Base path.
pub fn write_binding(repository: &Path) -> Result<(), ConfigError> {
    write_binding_in(&daemon_state_root()?, repository)
}

/// Records the bound Knowledge Base path in a daemon state directory.
pub fn write_binding_in(daemon_state: &Path, repository: &Path) -> Result<(), ConfigError> {
    let path = binding_pointer_path_in(daemon_state);
    std::fs::create_dir_all(path.parent().unwrap_or(&path)).map_err(other_error)?;
    let payload = serde_json::json!({ "repository": repository.to_string_lossy() });
    std::fs::write(&path, format!("{}\n", payload)).map_err(other_error)
}

/// Removes the binding pointer so that the daemon starts unbound.
pub fn clear_binding() -> Result<(), ConfigError> {
    clear_binding_in(&daemon_state_root()?)
}

/// Removes the binding pointer of a daemon state directory.
pub fn clear_binding_in(daemon_state: &Path) -> Result<(), ConfigError> {
    let path = binding_pointer_path_in(daemon_state);
    if path.exists() {
        std::fs::remove_file(&path).map_err(other_error)?;
    }
    Ok(())
}

/// The observed state of a candidate Knowledge Base path.
#[derive(Debug, Clone)]
pub struct RepositoryInspection {
    pub path: PathBuf,
    pub exists: bool,
    pub initialized: bool,
    pub inside_git_work_tree: bool,
    pub writable: bool,
}

/// Inspects a candidate Knowledge Base path without writing to it.
pub fn inspect_repository(path: &Path) -> RepositoryInspection {
    let exists = path.exists();
    let initialized = path.join("llmcorpus.toml").is_file();
    let inside_git_work_tree = path.is_dir() && inside_git_work_tree(path);
    let writable = if path.is_dir() {
        is_writable(path)
    } else {
        path.parent().is_some_and(is_writable)
    };
    RepositoryInspection {
        path: path.to_path_buf(),
        exists,
        initialized,
        inside_git_work_tree,
        writable,
    }
}

/// Reports whether the path is inside a Git work tree.
pub fn inside_git_work_tree(path: &Path) -> bool {
    Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

/// Creates a Git work tree at the path when it does not have one yet.
pub fn initialize_git_work_tree(path: &Path) -> Result<(), ConfigError> {
    std::fs::create_dir_all(path).map_err(other_error)?;
    let output = Command::new("git")
        .arg("init")
        .arg(path)
        .output()
        .map_err(|_| ConfigError::Invalid("git is not available".into()))?;
    if !output.status.success() {
        return Err(ConfigError::Invalid(
            "the Git work tree could not be created".into(),
        ));
    }
    Ok(())
}

/// Creates a Knowledge Base with the given runtime home and model endpoint.
pub fn create_knowledge_base(
    repository: &Path,
    runtime_home: &Path,
    model_endpoint: Option<&str>,
) -> Result<RuntimeStore, ConfigError> {
    std::fs::create_dir_all(repository).map_err(other_error)?;
    if !inside_git_work_tree(repository) {
        initialize_git_work_tree(repository)?;
    }
    initialize_repository_with_model(repository, runtime_home, model_endpoint)
}

/// Loads the configuration of an initialized Knowledge Base.
pub fn load_config(repository: &Path) -> Result<Config, ConfigError> {
    Config::load(repository)
}

/// Returns the token the daemon uses for a Knowledge Base.
pub fn effective_token(config: &Config) -> Result<String, ConfigError> {
    if let Ok(token) = std::env::var(&config.runtime.bearer_token_env) {
        let token = token.trim();
        if !token.is_empty() {
            return Ok(token.to_string());
        }
    }
    let path = crate::repo::api_token_path(&config.runtime.home);
    let raw =
        std::fs::read_to_string(&path).map_err(|source| ConfigError::Load { path, source })?;
    let token = raw.trim();
    if token.is_empty() {
        return Err(ConfigError::Invalid("the API token is empty".into()));
    }
    Ok(token.to_string())
}

fn canonical_repository(repository: &Path) -> PathBuf {
    repository
        .canonicalize()
        .unwrap_or_else(|_| repository.to_path_buf())
}

fn is_writable(path: &Path) -> bool {
    let probe = path.join(".llmcorpus-write-probe");
    match std::fs::write(&probe, b"") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

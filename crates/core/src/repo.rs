use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::config::{APPLICATION_SCHEMA_VERSION, render_default_config};
use crate::runtime::RuntimeStore;

pub const AUTHORITY_DIRECTORIES: [&str; 10] = [
    "areas",
    "chunks",
    "disputes",
    "extractions",
    "proposals",
    "raw",
    "raw-inbox",
    "relationships",
    "sources",
    "wiki",
];

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("repository is already initialized: {path}")]
    AlreadyInitialized { path: PathBuf },
    #[error("failed to load configuration: {path}")]
    Load {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid configuration syntax")]
    Parse {
        #[source]
        source: toml::de::Error,
    },
    #[error(
        "configuration schema version {found} is incompatible; expected {expected}; migrate or upgrade to a compatible runtime and restore schema version {expected}"
    )]
    IncompatibleSchema { found: i32, expected: i32 },
    #[error("invalid configuration: {0}")]
    Invalid(String),
    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

pub fn initialize_repository(
    repository: &Path,
    runtime_home: &Path,
) -> Result<RuntimeStore, ConfigError> {
    initialize_repository_with_model(repository, runtime_home, None)
}

/// Initializes a Knowledge Base, optionally with an explicit local model endpoint.
pub fn initialize_repository_with_model(
    repository: &Path,
    runtime_home: &Path,
    model_endpoint: Option<&str>,
) -> Result<RuntimeStore, ConfigError> {
    let config_path = repository.join("llmcorpus.toml");
    if config_path.exists() {
        return Err(ConfigError::AlreadyInitialized { path: config_path });
    }

    for directory in AUTHORITY_DIRECTORIES {
        std::fs::create_dir_all(repository.join(directory)).map_err(other_error)?;
    }
    std::fs::create_dir_all(runtime_home).map_err(other_error)?;
    let token_path = runtime_home.join("api-token");
    if !token_path.exists() {
        std::fs::write(&token_path, format!("{}\n", generate_api_token()?)).map_err(other_error)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o600))
                .map_err(other_error)?;
        }
    }

    std::fs::write(repository.join(".gitignore"), "/.DS_Store\n/raw-inbox/\n")
        .map_err(other_error)?;
    let config = render_default_config(&runtime_home.to_string_lossy(), model_endpoint);
    std::fs::write(&config_path, config).map_err(other_error)?;

    RuntimeStore::open(runtime_home).map_err(other_error)
}

pub(crate) fn other_error(error: impl std::fmt::Display) -> ConfigError {
    ConfigError::Other(anyhow::anyhow!(error.to_string()))
}

/// Returns the repository-relative path of a file inside the Knowledge Base.
pub fn relative_path(repository: &Path, path: &Path) -> String {
    path.strip_prefix(repository)
        .map(|stripped| stripped.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

pub fn api_token_path(runtime_home: &Path) -> PathBuf {
    runtime_home.join("api-token")
}

pub fn generate_api_token() -> Result<String, ConfigError> {
    let mut bytes = [0_u8; 32];
    use std::io::Read;
    let mut urandom = std::fs::File::open("/dev/urandom").map_err(other_error)?;
    urandom.read_exact(&mut bytes).map_err(other_error)?;
    let mut token = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        token.push_str(&format!("{byte:02x}"));
    }
    Ok(token)
}

pub fn expected_schema_version() -> i32 {
    APPLICATION_SCHEMA_VERSION
}

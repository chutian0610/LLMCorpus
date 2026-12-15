use std::fs;

use llmcorpus_core::{
    Config, DaemonLock, RuntimeStore, initialize_repository, runtime::RUNTIME_SCHEMA_VERSION,
};
use tempfile::TempDir;

#[test]
fn init_creates_runtime_and_rejects_second_init() {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    let runtime = workspace.path().join("runtime");

    initialize_repository(&repository, &runtime).unwrap();

    assert!(repository.join("llmcorpus.toml").is_file());
    for directory in ["areas", "chunks", "sources", "wiki", "raw-inbox"] {
        assert!(repository.join(directory).is_dir());
    }
    assert!(
        fs::read_to_string(repository.join(".gitignore"))
            .unwrap()
            .contains("raw-inbox/")
    );

    let store = RuntimeStore::open(&runtime).unwrap();
    assert_eq!(store.schema_version().unwrap(), RUNTIME_SCHEMA_VERSION);

    let second = initialize_repository(&repository, &runtime);
    assert!(second.is_err());
    assert_eq!(store.schema_version().unwrap(), RUNTIME_SCHEMA_VERSION);
}

#[test]
fn config_rejects_incompatible_schema() {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    let runtime = workspace.path().join("runtime");
    initialize_repository(&repository, &runtime).unwrap();
    let generated = fs::read_to_string(repository.join("llmcorpus.toml")).unwrap();
    fs::write(
        repository.join("llmcorpus.toml"),
        generated.replace("schema_version = 1", "schema_version = 2"),
    )
    .unwrap();

    assert!(matches!(
        Config::load(&repository),
        Err(llmcorpus_core::ConfigError::IncompatibleSchema { .. })
    ));
}

#[test]
fn daemon_lock_is_exclusive_per_runtime() {
    let workspace = TempDir::new().unwrap();
    let runtime = workspace.path().join("runtime");
    fs::create_dir_all(&runtime).unwrap();

    let held = DaemonLock::acquire(&runtime).unwrap();
    assert!(DaemonLock::acquire(&runtime).is_err());
    drop(held);
    assert!(DaemonLock::acquire(&runtime).is_ok());
}

#[test]
fn config_rejects_non_loopback_api_binding() {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    let runtime = workspace.path().join("runtime");
    initialize_repository(&repository, &runtime).unwrap();
    let generated = fs::read_to_string(repository.join("llmcorpus.toml")).unwrap();
    fs::write(
        repository.join("llmcorpus.toml"),
        generated.replace(
            "api_bind = \"127.0.0.1:7430\"",
            "api_bind = \"192.168.1.20:7430\"",
        ),
    )
    .unwrap();

    assert!(matches!(
        Config::load(&repository),
        Err(llmcorpus_core::ConfigError::Parse { source })
            if source.message().contains("loopback")
    ));
}

#[test]
fn runtime_store_rejects_incompatible_schema() {
    let workspace = TempDir::new().unwrap();
    let runtime = workspace.path().join("runtime");
    RuntimeStore::open(&runtime).unwrap();
    let connection = rusqlite::Connection::open(runtime.join("index.sqlite3")).unwrap();
    connection
        .pragma_update(None, "user_version", RUNTIME_SCHEMA_VERSION + 1)
        .unwrap();
    drop(connection);

    let result = RuntimeStore::open(&runtime);
    let Err(error) = result else {
        panic!("expected incompatible schema to fail");
    };
    assert!(error.to_string().contains(&format!(
        "schema version {} is incompatible",
        RUNTIME_SCHEMA_VERSION + 1
    )));
}

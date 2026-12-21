use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use llmcorpus_core::{
    Config, RawBlobStorage, RawIngestionService, RawResidencyService, RawTargetStatus,
    ResidencyError, RuntimeStore, initialize_repository, parse_raw_manifest,
    storage::{RawObjectHead, StorageError},
};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

struct ControlledStorage {
    objects: Mutex<HashMap<String, Vec<u8>>>,
    corrupt_get: Mutex<bool>,
}

impl ControlledStorage {
    fn new() -> Self {
        Self {
            objects: Mutex::new(HashMap::new()),
            corrupt_get: Mutex::new(false),
        }
    }

    fn set_corrupt_get(&self, corrupt: bool) {
        *self.corrupt_get.lock().unwrap() = corrupt;
    }
}

impl RawBlobStorage for ControlledStorage {
    fn put_original(
        &self,
        key: &str,
        content_sha256: &str,
        content: &[u8],
    ) -> Result<(), StorageError> {
        let found = format!("{:x}", Sha256::digest(content));
        if found != content_sha256 {
            return Err(StorageError::HashMismatch {
                expected: content_sha256.to_string(),
                found,
            });
        }
        self.objects
            .lock()
            .unwrap()
            .insert(key.to_string(), content.to_vec());
        Ok(())
    }

    fn head_original(&self, key: &str) -> Result<Option<RawObjectHead>, StorageError> {
        Ok(self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .map(|content| RawObjectHead {
                content_length: Some(content.len() as u64),
            }))
    }

    fn get_original(
        &self,
        key: &str,
        expected_content_sha256: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let mut content = self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or(StorageError::ObjectNotFound)?;
        if *self.corrupt_get.lock().unwrap() {
            content[0] ^= 1;
        }
        let found = format!("{:x}", Sha256::digest(&content));
        if found != expected_content_sha256 {
            return Err(StorageError::HashMismatch {
                expected: expected_content_sha256.to_string(),
                found,
            });
        }
        Ok(content)
    }
}

struct Fixture {
    _workspace: TempDir,
    repository: std::path::PathBuf,
    store: RuntimeStore,
}

fn fixture() -> Fixture {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &workspace.path().join("runtime")).unwrap();
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    Fixture {
        _workspace: workspace,
        repository,
        store,
    }
}

fn config(repository: &std::path::Path) -> Config {
    Config::load(repository).unwrap()
}

fn capture(fixture: &Fixture, storage: &Arc<ControlledStorage>) -> String {
    std::fs::write(
        fixture.repository.join("raw-inbox/example.md"),
        "# Example\n\nbody\n",
    )
    .unwrap();
    let ingestion = RawIngestionService::new(
        fixture.repository.clone(),
        config(&fixture.repository),
        fixture.store.clone(),
        storage.clone(),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let report = runtime.block_on(ingestion.run_once()).unwrap();
    assert_eq!(report.captured.len(), 1);
    report.captured[0].raw_id.clone()
}

#[test]
fn archive_restores_and_rejects_corrupt_download() {
    let fixture = fixture();
    let storage = Arc::new(ControlledStorage::new());
    let raw_id = capture(&fixture, &storage);
    let service = RawResidencyService::new(
        fixture.repository.clone(),
        config(&fixture.repository),
        fixture.store.clone(),
        storage.clone(),
        Arc::new(std::sync::Mutex::new(())),
    );

    let archived = service
        .set_lifecycle(&raw_id, RawTargetStatus::Archived)
        .unwrap();
    assert_eq!(archived.sync_state, "remote_only");
    assert!(
        !fixture
            .store
            .raw_residency(&raw_id)
            .unwrap()
            .unwrap()
            .local_resident
            .unwrap()
    );

    service
        .request_restore(&raw_id, RawTargetStatus::Active)
        .unwrap();
    storage.set_corrupt_get(true);
    assert!(matches!(
        service.reconcile(),
        Err(ResidencyError::Storage(StorageError::HashMismatch { .. }))
    ));
    let manifest = parse_raw_manifest(
        &std::fs::read_to_string(fixture.repository.join(format!("raw/{raw_id}.yaml"))).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest.lifecycle.status, "archived");
    assert_eq!(manifest.lifecycle.restore_requests.len(), 1);

    storage.set_corrupt_get(false);
    service.reconcile().unwrap();
    let manifest = parse_raw_manifest(
        &std::fs::read_to_string(fixture.repository.join(format!("raw/{raw_id}.yaml"))).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest.lifecycle.status, "active");
    assert!(manifest.lifecycle.restore_requests.is_empty());
    assert_eq!(
        fixture
            .store
            .raw_residency(&raw_id)
            .unwrap()
            .unwrap()
            .sync_state,
        "resident"
    );
}

#[test]
fn default_sync_can_be_disabled_without_disabling_restore() {
    let fixture = fixture();
    let generated = std::fs::read_to_string(fixture.repository.join("llmcorpus.toml")).unwrap();
    std::fs::write(
        fixture.repository.join("llmcorpus.toml"),
        generated.replace("sync_original_raw = true", "sync_original_raw = false"),
    )
    .unwrap();
    let storage = Arc::new(ControlledStorage::new());
    let raw_id = capture(&fixture, &storage);
    let cache = fixture
        .store
        .status("default")
        .unwrap()
        .runtime_home
        .parse::<std::path::PathBuf>()
        .unwrap()
        .join("raw-blobs");
    for entry in std::fs::read_dir(cache).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let service = RawResidencyService::new(
        fixture.repository.clone(),
        config(&fixture.repository),
        fixture.store.clone(),
        storage.clone(),
        Arc::new(std::sync::Mutex::new(())),
    );
    service.reconcile().unwrap();
    assert_eq!(
        fixture
            .store
            .raw_residency(&raw_id)
            .unwrap()
            .unwrap()
            .local_resident,
        None
    );

    service
        .set_lifecycle(&raw_id, RawTargetStatus::Archived)
        .unwrap();
    service
        .request_restore(&raw_id, RawTargetStatus::Active)
        .unwrap();
    service.reconcile().unwrap();
    assert_eq!(
        fixture
            .store
            .raw_residency(&raw_id)
            .unwrap()
            .unwrap()
            .local_resident,
        Some(true)
    );
}

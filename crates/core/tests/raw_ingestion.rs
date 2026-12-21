use std::{fs, sync::Arc};

use llmcorpus_core::{
    Config, RawIngestionReport, RawIngestionService, RuntimeStore,
    ingestion::hash_path,
    initialize_repository,
    storage::{FailingStorage, MemoryStorage},
};
use tempfile::TempDir;

struct TestRepository {
    _workspace: TempDir,
    repository: std::path::PathBuf,
    store: RuntimeStore,
}

fn repository() -> TestRepository {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    let runtime = workspace.path().join("runtime");
    initialize_repository(&repository, &runtime).unwrap();
    let generated = fs::read_to_string(repository.join("llmcorpus.toml")).unwrap();
    fs::write(
        repository.join("llmcorpus.toml"),
        generated
            .replace(
                "stability_interval_seconds = 2",
                "stability_interval_seconds = 1",
            )
            .replace("backoff_base_seconds = 2", "backoff_base_seconds = 1")
            .replace("backoff_max_seconds = 300", "backoff_max_seconds = 1"),
    )
    .unwrap();
    fs::write(repository.join(".gitignore"), "/.DS_Store\n/raw-inbox/\n").unwrap();
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    TestRepository {
        _workspace: workspace,
        repository,
        store,
    }
}

impl TestRepository {
    fn config(&self) -> Config {
        Config::load(&self.repository).unwrap()
    }
}

fn markdown() -> &'static str {
    "# Example\n\nAn observed clipping.\n"
}

#[test]
fn stable_markdown_is_captured_once_and_committed() {
    let test = repository();
    let inbox = test.repository.join("raw-inbox/example.md");
    fs::write(&inbox, markdown()).unwrap();
    let storage = Arc::new(MemoryStorage::new());
    let service = RawIngestionService::new(
        test.repository.clone(),
        test.config(),
        test.store.clone(),
        storage.clone(),
    );

    let report: RawIngestionReport = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(service.run_once())
        .unwrap();
    assert_eq!(report.captured.len(), 1);
    let raw = report.captured[0].clone();
    assert!(raw.raw_id.starts_with("raw_"));
    assert_eq!(raw.upload_state, "uploaded");

    let manifest_path = test
        .repository
        .join(format!("raw/{raw_id}.yaml", raw_id = raw.raw_id));
    let manifest = fs::read_to_string(&manifest_path).unwrap();
    assert!(manifest.contains("kind: original"));
    assert!(manifest.contains("upload_state: uploaded"));

    let git_log = std::process::Command::new("git")
        .arg("-C")
        .arg(&test.repository)
        .args(["log", "--oneline"])
        .output()
        .unwrap();
    assert!(git_log.status.success());
    assert_eq!(storage.puts("original").len(), 1);
    assert_eq!(test.store.list_raws().unwrap().len(), 1);

    let replay: RawIngestionReport = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(service.run_once())
        .unwrap();
    assert_eq!(replay.captured.len(), 0);
    assert_eq!(test.store.list_raws().unwrap().len(), 1);
    assert_eq!(storage.puts("original").len(), 1);
}

#[test]
fn identical_content_under_new_filename_deduplicates() {
    let test = repository();
    let first = test.repository.join("raw-inbox/first.md");
    fs::write(&first, markdown()).unwrap();
    let storage = Arc::new(MemoryStorage::new());
    let service = RawIngestionService::new(
        test.repository.clone(),
        test.config(),
        test.store.clone(),
        storage.clone(),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(service.run_once()).unwrap();

    let second = test.repository.join("raw-inbox/second.md");
    fs::write(&second, markdown()).unwrap();
    let report: RawIngestionReport = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(report.deduplicated.len(), 2);
    assert_eq!(test.store.list_raws().unwrap().len(), 1);
    assert_eq!(storage.puts("original").len(), 1);
    let commits = std::process::Command::new("git")
        .arg("-C")
        .arg(&test.repository)
        .args(["log", "--oneline"])
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&commits.stdout);
    assert_eq!(output.lines().count(), 2);
    assert!(output.contains("chore(chunks): commit"));
}

#[test]
fn failed_uploads_retry_then_dead_letter_without_manifest() {
    let test = repository();
    fs::write(test.repository.join("raw-inbox/example.md"), markdown()).unwrap();
    let storage = Arc::new(FailingStorage::new("WebDAV unavailable"));
    let service = RawIngestionService::new(
        test.repository.clone(),
        test.config(),
        test.store.clone(),
        storage.clone(),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for _ in 0..test.config().tasks.max_attempts {
        runtime.block_on(service.run_once()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
    }

    let tasks = test.store.list_tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].state, "dead_letter");
    assert_eq!(tasks[0].attempt_count, test.config().tasks.max_attempts);
    assert_eq!(test.store.list_raws().unwrap()[0].upload_state, "captured");
    assert!(
        fs::read_dir(test.repository.join("raw"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn captured_work_replays_without_duplicate_objects() {
    let test = repository();
    fs::write(test.repository.join("raw-inbox/example.md"), markdown()).unwrap();
    let storage = Arc::new(MemoryStorage::new());
    let service = RawIngestionService::new(
        test.repository.clone(),
        test.config(),
        test.store.clone(),
        storage.clone(),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let first = runtime.block_on(service.run_once()).unwrap();
    let raw_id = first.captured[0].raw_id.clone();

    let mut captured_after_kill = first.captured[0].clone();
    captured_after_kill.upload_state = "captured".to_string();
    captured_after_kill.manifest_committed = false;
    test.store
        .upsert_authoritative_raw(&captured_after_kill)
        .unwrap();
    fs::remove_file(
        test.repository
            .join(format!("raw/{raw_id}.yaml", raw_id = raw_id)),
    )
    .unwrap();
    test.store.reset_task_for_replay(&raw_id).unwrap();
    let runtime_home = test.config().runtime.home;
    let repository = test.repository.clone();
    let runtime_config = test.config();
    let reopened_store = {
        drop(test.store);
        RuntimeStore::open(&runtime_home).unwrap()
    };
    let reopened_service =
        RawIngestionService::new(repository, runtime_config, reopened_store.clone(), storage);
    let second = runtime.block_on(reopened_service.run_once()).unwrap();
    assert_eq!(second.resumed.len(), 1);
    assert_eq!(second.resumed[0].raw_id, raw_id);
    assert!(second.captured.is_empty());
    assert_eq!(reopened_store.list_raws().unwrap().len(), 1);
}

#[test]
fn unstable_or_invalid_markdown_is_not_captured() {
    let test = repository();
    let inbox = test.repository.join("raw-inbox");
    let unstable = inbox.join("unstable.md");
    fs::write(&unstable, markdown()).unwrap();
    let invalid = inbox.join("invalid.md");
    fs::write(&invalid, [0xff, 0xfe, 0x00]).unwrap();
    let unstable_path = unstable.clone();
    let storage = Arc::new(MemoryStorage::new());
    let service = RawIngestionService::new(
        test.repository.clone(),
        test.config(),
        test.store.clone(),
        storage.clone(),
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(hash_path(&unstable_path)).unwrap();

    let report = runtime.block_on(async {
        let writer = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            fs::write(&unstable_path, "# Changed\n").unwrap();
        });
        let result = service.run_once().await.unwrap();
        writer.await.unwrap();
        result
    });
    assert_eq!(report.captured.len(), 0);
    assert_eq!(report.invalid, ["invalid.md"]);
    assert_eq!(report.unstable, ["unstable.md"]);
    assert!(test.store.list_raws().unwrap().is_empty());
    assert!(storage.puts("original").is_empty());
    assert!(
        fs::read_dir(test.repository.join("raw"))
            .unwrap()
            .next()
            .is_none()
    );
}

#[test]
fn failed_upload_retries_after_backoff() {
    let test = repository();
    fs::write(test.repository.join("raw-inbox/example.md"), markdown()).unwrap();
    let generated = fs::read_to_string(test.repository.join("llmcorpus.toml")).unwrap();
    fs::write(
        test.repository.join("llmcorpus.toml"),
        generated
            .replace("backoff_base_seconds = 1", "backoff_base_seconds = 3")
            .replace("backoff_max_seconds = 1", "backoff_max_seconds = 60"),
    )
    .unwrap();
    let config = Config::load(&test.repository).unwrap();
    let storage = Arc::new(FailingStorage::new("WebDAV unavailable"));
    let service =
        RawIngestionService::new(test.repository.clone(), config, test.store.clone(), storage);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(service.run_once()).unwrap();
    let immediate = runtime.block_on(service.run_once()).unwrap();
    println!("{:?} {:?}", immediate, test.store.list_tasks().unwrap());
    assert_eq!(immediate.captured.len(), 0);
    assert_eq!(test.store.list_tasks().unwrap()[0].attempt_count, 1);

    std::thread::sleep(std::time::Duration::from_millis(3100));
    runtime.block_on(service.run_once()).unwrap();
    assert_eq!(test.store.list_tasks().unwrap()[0].attempt_count, 2);
}

#[test]
fn raw_manifests_rebuild_runtime_state_without_duplicate_authority() {
    let (workspace, repository, config, storage) = {
        let test = repository();
        fs::write(test.repository.join("raw-inbox/example.md"), markdown()).unwrap();
        let storage = Arc::new(MemoryStorage::new());
        let service = RawIngestionService::new(
            test.repository.clone(),
            test.config(),
            test.store.clone(),
            storage.clone(),
        );
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(service.run_once()).unwrap();
        let TestRepository {
            _workspace: workspace,
            repository,
            store,
        } = test;
        drop(service);
        drop(store);
        (
            workspace,
            repository.clone(),
            Config::load(&repository).unwrap(),
            storage.clone(),
        )
    };
    let runtime_home = config.runtime.home.clone();
    fs::remove_dir_all(&runtime_home).unwrap();
    let store = RuntimeStore::open(&runtime_home).unwrap();
    let service =
        RawIngestionService::new(repository.clone(), config, store.clone(), storage.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let report = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(report.captured.len(), 0);
    assert_eq!(report.deduplicated.len(), 1);
    assert_eq!(store.list_raws().unwrap().len(), 1);
    assert_eq!(storage.puts("original").len(), 1);

    let commits = std::process::Command::new("git")
        .arg("-C")
        .arg(&repository)
        .args(["log", "--oneline"])
        .output()
        .unwrap();
    let output = String::from_utf8_lossy(&commits.stdout);
    assert_eq!(output.lines().count(), 2);
    assert!(output.contains("chore(chunks): commit"));
    let _ = workspace;
}

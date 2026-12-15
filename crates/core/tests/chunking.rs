use std::{fs, path::Path, sync::Arc};

use llmcorpus_core::{
    ChunkSetManifest, CitationReference, Config, MemoryStorage, RawBlobStorage,
    RawIngestionService, RuntimeStore, StableId, initialize_repository,
    runtime::{RawOrigin, RawRecord},
    segment_markdown,
};
use tempfile::TempDir;

struct TestRepository {
    _workspace: TempDir,
    repository: std::path::PathBuf,
    config: Config,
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
        generated.replace(
            "stability_interval_seconds = 2",
            "stability_interval_seconds = 1",
        ),
    )
    .unwrap();
    fs::write(
        repository.join(".gitignore"),
        "/.DS_Store\n/raw-inbox/\n/runtime/\n",
    )
    .unwrap();
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    TestRepository {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

fn markdown() -> &'static str {
    "# Example\n\nFirst evidence paragraph.\n\n## Details\n\nSecond evidence paragraph.\n"
}

fn scan(test: &TestRepository) -> RawRecordId {
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let service = RawIngestionService::new(
        test.repository.clone(),
        test.config.clone(),
        test.store.clone(),
        storage,
    );
    let report = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(service.run_once())
        .unwrap();
    assert_eq!(report.captured.len(), 1);
    report.captured[0].raw_id.clone()
}

type RawRecordId = String;

#[test]
fn raw_ingestion_commits_deterministic_immutable_chunk_manifests() {
    let test = repository();
    fs::write(test.repository.join("raw-inbox/example.md"), markdown()).unwrap();
    let raw_id = scan(&test);

    let sets = test.store.list_chunk_sets().unwrap();
    assert_eq!(sets.len(), 1);
    let chunks = test.store.list_chunks().unwrap();
    assert_eq!(chunks.len(), 2);
    assert!(chunks[0].chunk_id.starts_with("chunk_"));
    assert!(chunks[0].chunk_set_id.starts_with("chunkset_"));
    assert_eq!(chunks[0].original_raw_id, raw_id);
    assert_eq!(chunks[0].readable_raw_id, raw_id);
    assert_eq!(chunks[0].heading_path, ["Example"]);
    assert_eq!(chunks[0].text, "First evidence paragraph.");
    assert_eq!(chunks[1].heading_path, ["Example", "Details"]);
    assert!(chunks[0].byte_start < chunks[0].byte_end);

    let manifest_path = test
        .repository
        .join("chunks")
        .join(&raw_id)
        .join(format!("{}.yaml", chunks[0].chunk_set_id));
    let manifest = fs::read_to_string(manifest_path).unwrap();
    assert!(manifest.contains("algorithm: markdown-headings-v1"));
    assert!(manifest.contains("original_raw_id:"));
    assert!(manifest.contains("readable_raw_id:"));

    let git_log = git(&test.repository, ["log", "--oneline", "--", "chunks"]);
    assert!(git_log.contains("chore(chunks): commit"));
}

#[test]
fn segmentation_is_stable_and_citation_validation_is_explicit() {
    let test = repository();
    let raw_id = StableId::generate("raw_").unwrap();
    let set_id = StableId::generate("chunkset_").unwrap();
    let first = segment_markdown(&raw_id, &set_id, markdown()).unwrap();
    let second = segment_markdown(&raw_id, &set_id, markdown()).unwrap();
    assert_eq!(first, second);
    assert_eq!(first[0].content_sha256, second[0].content_sha256);

    let manifest = ChunkSetManifest::new(
        raw_id.as_str(),
        raw_id.as_str(),
        &set_id,
        markdown(),
        "2026-12-15T00:00:00Z",
    )
    .unwrap();
    test.store.save_chunk_set(&manifest).unwrap();
    let raw = RawRecord {
        raw_id: raw_id.as_str().to_string(),
        original_filename: "example.md".to_string(),
        origin: RawOrigin {
            kind: "obsidian_clip".to_string(),
            local_relative_path: None,
        },
        content_sha256: manifest.source_sha256.clone(),
        size_bytes: markdown().len() as u64,
        captured_at: "2026-12-15T00:00:00Z".to_string(),
        lifecycle: "active".to_string(),
        upload_state: "uploaded".to_string(),
        storage_key: format!("raw/{}", manifest.source_sha256),
        deduplication_state: "canonical".to_string(),
        manifest_committed: true,
    };
    test.store.upsert_authoritative_raw(&raw).unwrap();
    let reference = CitationReference {
        chunk_set_id: manifest.chunk_set_id.clone(),
        chunk_id: manifest.chunks[0].chunk_id.clone(),
        content_sha256: manifest.chunks[0].content_sha256.clone(),
    };
    test.store
        .validate_citations(std::slice::from_ref(&reference))
        .unwrap();

    let mismatched = CitationReference {
        content_sha256: "0".repeat(64),
        chunk_set_id: reference.chunk_set_id.clone(),
        chunk_id: reference.chunk_id.clone(),
    };
    let error = test.store.validate_citations(&[mismatched]).unwrap_err();
    assert!(error.to_string().contains("hash mismatch"));

    let duplicate = CitationReference {
        chunk_set_id: reference.chunk_set_id.clone(),
        chunk_id: reference.chunk_id.clone(),
        content_sha256: reference.content_sha256.clone(),
    };
    let error = test
        .store
        .validate_citations(&[reference.clone(), duplicate])
        .unwrap_err();
    assert!(error.to_string().contains("duplicate citation"));

    let invalid = CitationReference {
        chunk_set_id: set_id.as_str().to_string(),
        chunk_id: "not-a-chunk".to_string(),
        content_sha256: reference.content_sha256,
    };
    let error = test.store.validate_citations(&[invalid]).unwrap_err();
    assert!(error.to_string().contains("invalid citation"));

    let missing = CitationReference {
        chunk_set_id: set_id.as_str().to_string(),
        chunk_id: StableId::generate("chunk_").unwrap().as_str().to_string(),
        content_sha256: "0".repeat(64),
    };
    let error = test.store.validate_citations(&[missing]).unwrap_err();
    assert!(error.to_string().contains("does not resolve"));
}

#[test]
fn immutable_chunk_sets_reject_changed_records() {
    let test = repository();
    fs::write(test.repository.join("raw-inbox/example.md"), markdown()).unwrap();
    scan(&test);
    let chunks = test.store.list_chunks().unwrap();
    let manifest_path = test
        .repository
        .join("chunks")
        .join(&chunks[0].original_raw_id)
        .join(format!("{}.yaml", chunks[0].chunk_set_id));
    let mut manifest: ChunkSetManifest =
        serde_yaml::from_str(&fs::read_to_string(manifest_path).unwrap()).unwrap();
    manifest.chunks[0].heading_path = vec!["Changed heading".to_string()];
    let error = test.store.save_chunk_set(&manifest).unwrap_err();
    assert!(error.to_string().contains("immutable"));
}

#[test]
fn code_fences_are_not_structural_headings() {
    let raw_id = StableId::generate("raw_").unwrap();
    let set_id = StableId::generate("chunkset_").unwrap();
    let source = "# Example\n\n```text\n# Not a heading\n```\n\nAfter the fence.\n";
    let chunks = segment_markdown(&raw_id, &set_id, source).unwrap();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].heading_path, ["Example"]);
    assert!(chunks[0].text.contains("# Not a heading"));
    assert_eq!(chunks[1].heading_path, ["Example"]);
    assert_eq!(chunks[1].text, "After the fence.");
}

#[test]
fn changing_segmentation_creates_a_new_immutable_set() {
    let test = repository();
    fs::write(test.repository.join("raw-inbox/example.md"), markdown()).unwrap();
    scan(&test);
    let original_sets = test.store.list_chunk_sets().unwrap();
    assert_eq!(original_sets.len(), 1);
    let original_chunks = test.store.list_chunks().unwrap();
    let manifest_path = test
        .repository
        .join("chunks")
        .join(&original_chunks[0].original_raw_id)
        .join(format!("{}.yaml", original_chunks[0].chunk_set_id));
    let mut old_manifest: ChunkSetManifest =
        serde_yaml::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    old_manifest.algorithm = "markdown-headings-v0".to_string();
    fs::write(
        &manifest_path,
        serde_yaml::to_string(&old_manifest).unwrap(),
    )
    .unwrap();

    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let service = RawIngestionService::new(
        test.repository.clone(),
        test.config.clone(),
        test.store.clone(),
        storage,
    );
    let report = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(service.run_once())
        .unwrap();
    assert_eq!(report.deduplicated.len(), 1);

    let sets = test.store.list_chunk_sets().unwrap();
    let chunks = test.store.list_chunks().unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!(chunks.len(), 4);
    assert_eq!(sets[0], original_sets[0]);
    assert_eq!(
        chunks[0].chunk_id, original_chunks[0].chunk_id,
        "existing Chunk IDs must not be rewritten"
    );
    assert_ne!(sets[0].chunk_set_id, sets[1].chunk_set_id);
    assert_ne!(chunks[0].chunk_id, chunks[2].chunk_id);
}

#[test]
fn deleting_the_index_preserves_and_rebuilds_chunk_projections() {
    let test = repository();
    fs::write(test.repository.join("raw-inbox/example.md"), markdown()).unwrap();
    scan(&test);
    let original_chunks = test.store.list_chunks().unwrap();
    let original_tasks = test.store.list_tasks().unwrap();
    delete_index(test.config.runtime.home.as_path());

    let rebuilt_store = RuntimeStore::open(&test.config.runtime.home).unwrap();
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let service = RawIngestionService::new(
        test.repository.clone(),
        test.config.clone(),
        rebuilt_store.clone(),
        storage,
    );
    let report = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(service.rebuild_index())
        .unwrap();
    assert_eq!(report.raw_count, 1);
    assert_eq!(report.chunk_set_count, 1);
    assert_eq!(report.chunk_count, 2);
    assert_eq!(report.task_count, 1);
    assert_eq!(rebuilt_store.list_chunks().unwrap(), original_chunks);
    assert_eq!(
        rebuilt_store.list_tasks().unwrap().len(),
        original_tasks.len()
    );
}

fn delete_index(runtime_home: &Path) {
    for name in ["index.sqlite3", "index.sqlite3-wal", "index.sqlite3-shm"] {
        let path = runtime_home.join(name);
        if path.exists() {
            fs::remove_file(path).unwrap();
        }
    }
}

fn git<const COUNT: usize>(repository: &Path, arguments: [&str; COUNT]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

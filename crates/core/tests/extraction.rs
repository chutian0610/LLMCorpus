use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use llmcorpus_core::{
    Config, ExtractionRecord, ExtractionService, IngestionModelClient, MemoryStorage,
    ModelCompletionRequest, ModelCompletionResponse, ModelUsage, RawBlobStorage,
    RawIngestionService, RuntimeStore, initialize_repository,
};
use serde_json::{Value, json};
use tempfile::TempDir;

struct DeterministicModelClient {
    responses: Mutex<VecDeque<Result<String, String>>>,
    calls: Mutex<usize>,
}

impl DeterministicModelClient {
    fn new(responses: Vec<Result<String, String>>) -> Self {
        Self {
            responses: Mutex::new(responses.into()),
            calls: Mutex::new(0),
        }
    }

    fn call_count(&self) -> usize {
        *self.calls.lock().unwrap()
    }
}

impl IngestionModelClient for DeterministicModelClient {
    fn complete(
        &self,
        _request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        *self.calls.lock().unwrap() += 1;
        let response = self
            .responses
            .lock()
            .unwrap()
            .pop_front()
            .expect("deterministic model response queue is empty");
        let content = response.map_err(anyhow::Error::msg)?;
        Ok(ModelCompletionResponse {
            content: content.clone(),
            response_text: content,
            usage: ModelUsage {
                prompt_tokens: 21,
                completion_tokens: 42,
                total_tokens: 63,
            },
        })
    }
}

struct TestSystem {
    _workspace: TempDir,
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
}

fn test_system(overrides: &[(&str, &str)]) -> TestSystem {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &workspace.path().join("runtime")).unwrap();
    let generated = std::fs::read_to_string(repository.join("llmcorpus.toml")).unwrap();
    let mut configuration = generated.replace(
        "stability_interval_seconds = 2",
        "stability_interval_seconds = 1",
    );
    for (find, replacement) in overrides {
        configuration = configuration.replace(find, replacement);
    }
    std::fs::write(repository.join("llmcorpus.toml"), configuration).unwrap();
    std::fs::write(
        repository.join(".gitignore"),
        "/.DS_Store\n/raw-inbox/\n/runtime/\n",
    )
    .unwrap();
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "add",
            ".gitignore",
            "llmcorpus.toml",
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            "chore(test): initialize repository",
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    std::fs::write(
        repository.join("raw-inbox/example.md"),
        "# Example\n\nFirst evidence.\n\n## Details\n\nSecond evidence.\n",
    )
    .unwrap();
    TestSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

fn ingest(system: &TestSystem) -> Vec<Value> {
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = RawIngestionService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
        storage,
    );
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(ingestion.run_once()).unwrap();
    system
        .store
        .list_chunks()
        .unwrap()
        .into_iter()
        .map(|chunk| {
            json!({
                "chunk_set_id": chunk.chunk_set_id,
                "chunk_id": chunk.chunk_id,
                "content_sha256": chunk.content_sha256,
                "text": chunk.text
            })
        })
        .collect()
}

fn valid_output(chunks: &[Value]) -> String {
    let assertion_citation = json!({
        "chunk_set_id": chunks[0]["chunk_set_id"],
        "chunk_id": chunks[0]["chunk_id"],
        "content_sha256": chunks[0]["content_sha256"]
    });
    let relationship_citation = json!({
        "chunk_set_id": chunks[1]["chunk_set_id"],
        "chunk_id": chunks[1]["chunk_id"],
        "content_sha256": chunks[1]["content_sha256"]
    });
    json!({
        "title": "Example Evidence",
        "source_reference": "example.md",
        "language": "en",
        "summary": "A concise governed summary.",
        "key_points": ["It supplies two stable evidence segments."],
        "structure": "A top-level heading followed by a details heading.",
        "candidate_assertions": [{
            "text": "The example contains first evidence.",
            "confidence": 0.9,
            "classification": "claim",
            "citations": [assertion_citation]
        }],
        "candidate_relationships": [{
            "from_page_title": "Example Evidence",
            "to_page_title": "Related Topic",
            "relation_type": "related_to",
            "confidence": 0.7,
            "citations": [relationship_citation]
        }],
        "candidate_classifications": ["technical-reference"],
        "candidate_area_hints": [{
            "title": "Distributed Systems",
            "aliases": ["Distribution"],
            "confidence": 0.8,
            "inclusion_criteria": "Evidence about consensus and replication.",
            "citations": [assertion_citation]
        }],
        "candidate_topic_hints": [{
            "title": "consensus",
            "confidence": 0.9,
            "citations": [assertion_citation]
        }]
    })
    .to_string()
}

fn extraction_service(
    system: &TestSystem,
    client: Arc<DeterministicModelClient>,
) -> ExtractionService {
    ExtractionService::new(
        &system.repository,
        system.config.clone(),
        system.store.clone(),
        client,
    )
}

fn backdate_attempt(system: &TestSystem) {
    let connection =
        rusqlite::Connection::open(system.config.runtime.home.join("index.sqlite3")).unwrap();
    connection
        .execute(
            "UPDATE ingestion_tasks SET updated_at = '2020-01-01T00:00:00.000Z' WHERE task_key LIKE 'extraction:%'",
            [],
        )
        .unwrap();
}

#[test]
fn extraction_succeeds_replays_and_keeps_prompts_out_of_git() {
    let system = test_system(&[]);
    std::fs::write(
        system.repository.join("wiki/page_01EXAMPLEULID00000000.md"),
        "---\npage_id: page_01EXAMPLEULID00000000\ntitle: Related Topic\nstatus: active\n---\n\n# Related Topic\n\n## Summary\n\nTopic summary.\n\n## Assertions\n\n_None_\n\n## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n\n## Sources\n\n_None_\n",
    )
    .unwrap();
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "add",
            "wiki/page_01EXAMPLEULID00000000.md",
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let committed = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            "chore(wiki): add related topic page",
        ])
        .output()
        .unwrap();
    assert!(committed.status.success());
    let chunks = ingest(&system);
    let client = Arc::new(DeterministicModelClient::new(vec![Ok(valid_output(
        &chunks,
    ))]));
    let service = extraction_service(&system, client.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let report = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(report.processed.len(), 1);
    assert_eq!(report.processed[0].state, "completed");

    let sources = system.store.list_sources().unwrap();
    assert_eq!(sources.len(), 1);
    let source = &sources[0];
    assert_eq!(source.title, "Example Evidence");
    assert_eq!(source.original_raw_id, source.readable_raw_id);
    assert_eq!(source.candidate_assertions.len(), 1);
    assert!(
        source.candidate_assertions[0]
            .candidate_id
            .starts_with("cad_")
    );
    assert_eq!(source.candidate_assertions[0].lifecycle_status, "new");
    assert_eq!(source.candidate_relationships.len(), 1);
    assert!(
        source.candidate_relationships[0]
            .candidate_relationship_id
            .starts_with("crel_")
    );
    assert_eq!(
        source.candidate_relationships[0].relation_type,
        "related_to"
    );
    assert_eq!(
        source.candidate_relationships[0].to_page_title,
        "Related Topic"
    );
    assert_eq!(
        source.candidate_relationships[0].to_page_id.as_deref(),
        Some("page_01EXAMPLEULID00000000")
    );
    assert_eq!(
        source.candidate_relationships[0].from_page_title,
        "Example Evidence"
    );
    assert_eq!(source.candidate_relationships[0].from_page_id, None);
    assert_eq!(source.candidate_area_hints.len(), 1);
    let area_hint = &source.candidate_area_hints[0];
    assert!(area_hint.candidate_area_id.starts_with("carea_"));
    assert_eq!(area_hint.title, "Distributed Systems");
    assert_eq!(area_hint.aliases, vec!["Distribution"]);
    assert_eq!(area_hint.confidence, 0.8);
    assert_eq!(
        area_hint.inclusion_criteria,
        "Evidence about consensus and replication."
    );
    assert_eq!(area_hint.lifecycle_status, "new");
    assert_eq!(area_hint.extraction_record_id, source.extraction_record_id);
    assert_eq!(source.candidate_topic_hints.len(), 1);
    let topic_hint = &source.candidate_topic_hints[0];
    assert!(topic_hint.candidate_topic_id.starts_with("ctopic_"));
    assert_eq!(topic_hint.title, "consensus");
    assert_eq!(topic_hint.lifecycle_status, "new");

    let page_path = system
        .repository
        .join("sources")
        .join(format!("{}.md", source.source_id));
    let page = std::fs::read_to_string(&page_path).unwrap();
    for heading in [
        "## Summary",
        "## Key Points",
        "## Structure",
        "## Candidate Assertions",
        "## Candidate Relationships",
        "## Candidate Areas",
        "## Candidate Topics",
        "## Related Wiki Pages",
    ] {
        assert!(page.contains(heading), "missing {heading}");
    }
    assert!(page.contains("`page_01EXAMPLEULID00000000` (Related Topic)"));
    assert!(page.contains("Example Evidence (unresolved)"));

    let records = system.store.list_extraction_records().unwrap();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_extraction_record(record);
    assert!(std::path::Path::new(&record.prompt_path).is_file());
    assert!(std::path::Path::new(&record.response_path).is_file());
    assert!(
        !record
            .prompt_path
            .starts_with(system.repository.to_string_lossy().as_ref())
            && !record
                .response_path
                .starts_with(system.repository.to_string_lossy().as_ref())
    );
    let extraction_path = system
        .repository
        .join("extractions")
        .join(&source.source_id)
        .join(format!("{}.yaml", record.extraction_id));
    let extraction_yaml = std::fs::read_to_string(extraction_path).unwrap();
    assert!(extraction_yaml.contains("prompt_template_id: source-extraction-v3"));
    assert!(extraction_yaml.contains("prompt_tokens: 21"));
    assert!(!extraction_yaml.contains("First evidence."));
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .arg("status")
        .arg("--porcelain")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "");

    let commits_before_reopen = {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(&system.repository)
            .args(["rev-list", "--count", "HEAD"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout)
            .trim()
            .parse::<usize>()
            .unwrap()
    };
    let source_id = source.source_id.clone();
    let extraction_id = record.extraction_id.clone();
    drop(sources);
    drop(service);
    let connection =
        rusqlite::Connection::open(system.config.runtime.home.join("index.sqlite3")).unwrap();
    connection.execute("DELETE FROM sources", []).unwrap();
    connection
        .execute("DELETE FROM extraction_records", [])
        .unwrap();
    connection
        .execute(
            "UPDATE ingestion_tasks SET state = 'extracting' WHERE task_key LIKE 'extraction:%'",
            [],
        )
        .unwrap();
    drop(connection);
    let reopened_store = {
        drop(system.store);
        RuntimeStore::open(&system.config.runtime.home).unwrap()
    };
    let reopened_service = ExtractionService::new(
        system.repository.clone(),
        system.config.clone(),
        reopened_store.clone(),
        client.clone(),
    );
    let replay = runtime.block_on(reopened_service.run_once()).unwrap();
    assert_eq!(report.skipped.len(), 0);
    assert_eq!(replay.processed.len(), 0);
    assert_eq!(replay.skipped.len(), 1);
    assert_eq!(client.call_count(), 1);
    assert_eq!(reopened_store.list_sources().unwrap().len(), 1);
    assert_eq!(
        reopened_store
            .list_extraction_records()
            .unwrap()
            .iter()
            .filter(|record| record.extraction_id == extraction_id)
            .count(),
        1
    );
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(&system.repository)
        .args(["rev-list", "--count", "HEAD"])
        .output()
        .unwrap();
    let commits_after_reopen: usize = String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap();
    assert_eq!(commits_after_reopen, commits_before_reopen);
    reopened_store.reset_projections().unwrap();
    let replayed_projection = runtime.block_on(reopened_service.run_once()).unwrap();
    assert_eq!(replayed_projection.processed.len(), 0);
    assert_eq!(reopened_store.list_sources().unwrap().len(), 1);
    assert_eq!(reopened_store.list_extraction_records().unwrap().len(), 1);
    assert_eq!(
        source_id,
        reopened_store.list_sources().unwrap()[0].source_id
    );
    assert_eq!(client.call_count(), 1);
}

fn assert_extraction_record(record: &ExtractionRecord) {
    assert!(record.extraction_id.starts_with("ext_"));
    assert!(record.source_id.is_some());
    assert_eq!(record.prompt_template_id, "source-extraction-v3");
    assert_eq!(record.prompt_schema_version, "source-extraction-schema-v3");
    assert_eq!(record.input_chunks.len(), 2);
    assert_eq!(record.output_sha256.as_deref().map(str::len), Some(64));
    assert!(record.completed_at.is_some());
    assert!(record.attempt_count >= 1);
    assert_eq!(record.state, "completed");
}

#[test]
fn schema_invalid_output_retries_then_succeeds() {
    let system = test_system(&[
        ("max_attempts = 5", "max_attempts = 3"),
        ("backoff_base_seconds = 2", "backoff_base_seconds = 1"),
    ]);
    let chunks = ingest(&system);
    let client = Arc::new(DeterministicModelClient::new(vec![
        Ok("not-json".to_string()),
        Ok(r#"{"unknown":true}"#.to_string()),
        Ok(valid_output(&chunks)),
    ]));
    let service = extraction_service(&system, client.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();

    let first = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(first.processed[0].state, "retrying");
    backdate_attempt(&system);
    let second = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(second.processed[0].state, "retrying");
    backdate_attempt(&system);
    let third = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(third.processed[0].state, "completed");
    assert_eq!(client.call_count(), 3);
    assert_eq!(system.store.list_sources().unwrap().len(), 1);
    let tasks = system.store.list_tasks().unwrap();
    assert_eq!(
        tasks
            .iter()
            .find(|task| task.task_key.starts_with("extraction:"))
            .unwrap()
            .attempt_count,
        3
    );
}

#[test]
fn malformed_output_dead_letters_without_source() {
    let system = test_system(&[
        ("max_attempts = 5", "max_attempts = 2"),
        ("backoff_base_seconds = 2", "backoff_base_seconds = 1"),
    ]);
    ingest(&system);
    let client = Arc::new(DeterministicModelClient::new(vec![
        Ok("not-json".to_string()),
        Ok("not-json".to_string()),
    ]));
    let service = extraction_service(&system, client.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(service.run_once()).unwrap();
    backdate_attempt(&system);
    let report = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(report.processed[0].state, "dead_letter");
    assert_eq!(client.call_count(), 2);
    assert!(system.store.list_sources().unwrap().is_empty());
    let tasks = system.store.list_tasks().unwrap();
    assert!(
        tasks
            .iter()
            .find(|task| task.task_key.starts_with("extraction:"))
            .unwrap()
            .state
            == "dead_letter"
    );
    assert_eq!(system.store.list_extraction_records().unwrap().len(), 2);
}

#[test]
fn citation_hash_mismatch_is_rejected() {
    let system = test_system(&[
        ("max_attempts = 5", "max_attempts = 2"),
        ("backoff_base_seconds = 2", "backoff_base_seconds = 1"),
    ]);
    let chunks = ingest(&system);
    let output = valid_output(&chunks).replace(
        chunks[0]["content_sha256"].as_str().unwrap(),
        &"0".repeat(64),
    );
    let client = Arc::new(DeterministicModelClient::new(vec![
        Ok(output.clone()),
        Ok(output),
    ]));
    let service = extraction_service(&system, client.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(service.run_once()).unwrap();
    backdate_attempt(&system);
    let report = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(report.processed[0].state, "dead_letter");
    assert!(
        report.processed[0]
            .error
            .as_ref()
            .unwrap()
            .contains("citation hash mismatch")
    );
    assert!(system.store.list_sources().unwrap().is_empty());
}

#[test]
fn sensitivity_boundary_blocks_model_dispatch() {
    let system = test_system(&[(
        "model_dispatch = [\"local-only\", \"private\", \"public\"]",
        "model_dispatch = [\"public\"]",
    )]);
    ingest(&system);
    let client = Arc::new(DeterministicModelClient::new(vec![]));
    let service = extraction_service(&system, client.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let report = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(report.processed[0].state, "dead_letter");
    assert!(
        report.processed[0]
            .error
            .as_ref()
            .unwrap()
            .contains("sensitivity boundary")
    );
    assert_eq!(client.call_count(), 0);
    assert!(system.store.list_sources().unwrap().is_empty());
}

#[test]
fn intercepted_content_dead_letters_without_dispatch() {
    let system = test_system(&[(
        "intercept_patterns = [\"secret\", \"token\", \"credential\", \"private-path\"]",
        "intercept_patterns = [\"credential\"]",
    )]);
    std::fs::write(
        system.repository.join("raw-inbox/leak.md"),
        "# Example\n\ncredential = local-secret\n",
    )
    .unwrap();
    ingest(&system);
    let client = Arc::new(DeterministicModelClient::new(vec![]));
    let service = extraction_service(&system, client.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let report = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(report.processed.len(), 2);
    assert!(report.processed.iter().any(|outcome| {
        outcome.state == "dead_letter"
            && outcome
                .error
                .as_ref()
                .unwrap()
                .contains("sensitivity interception")
    }));
    assert_eq!(client.call_count(), 1);
}

#[test]
fn candidates_may_share_one_evidence_reference() {
    let system = test_system(&[]);
    let chunks = ingest(&system);
    let citation = json!({
        "chunk_set_id": chunks[0]["chunk_set_id"],
        "chunk_id": chunks[0]["chunk_id"],
        "content_sha256": chunks[0]["content_sha256"]
    });
    let output = json!({
        "title": "Example Evidence",
        "source_reference": "example.md",
        "language": "en",
        "summary": "Shared evidence summary.",
        "key_points": ["The same chunk supports two candidates."],
        "structure": "One heading and one paragraph.",
        "candidate_assertions": [{
            "text": "The example contains first evidence.",
            "confidence": 0.9,
            "classification": "claim",
            "citations": [citation]
        }],
        "candidate_relationships": [{
            "from_page_title": "Example Evidence",
            "to_page_title": "Related Topic",
            "relation_type": "related_to",
            "confidence": 0.7,
            "citations": [citation]
        }],
        "candidate_classifications": ["technical-reference"]
    })
    .to_string();
    let client = Arc::new(DeterministicModelClient::new(vec![Ok(output)]));
    let service = extraction_service(&system, client.clone());
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let report = runtime.block_on(service.run_once()).unwrap();
    assert_eq!(report.processed[0].state, "completed");
    assert_eq!(client.call_count(), 1);
}

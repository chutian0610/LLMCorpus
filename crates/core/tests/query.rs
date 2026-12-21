use std::{path::PathBuf, sync::Arc};

use llmcorpus_core::{
    AssertionBlock, ChunkSetManifest, Config, QueryModelClient, QueryRequest, QueryService,
    QueryTool, RawOrigin, RawRecord, RuntimeStore, SourceRecord, StableId, WikiPageDocument,
    WikiPageSource, initialize_repository, render_source_page, render_wiki_page,
};
use serde_json::Value;
use tempfile::TempDir;

struct TestSystem {
    _workspace: TempDir,
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
}

struct StaticModel {
    content: &'static str,
}

#[async_trait::async_trait]
impl QueryModelClient for StaticModel {
    async fn complete(
        &self,
        _prompt: &str,
        _max_output_tokens: u32,
    ) -> Result<llmcorpus_core::QueryModelResponse, anyhow::Error> {
        let value: Value = serde_json::from_str(self.content)?;
        Ok(serde_json::from_value(value)?)
    }
}

fn test_system() -> TestSystem {
    let _workspace = TempDir::new().unwrap();
    let repository = _workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &_workspace.path().join("runtime")).unwrap();
    let mut config = Config::load(&repository).unwrap();
    config.query_agent.max_tool_calls = 8;
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    TestSystem {
        _workspace,
        repository,
        config,
        store,
    }
}

fn write_corpus(system: &TestSystem, query: &str) -> String {
    let raw_id = StableId::generate("raw_").unwrap().as_str().to_string();
    let chunk_set = StableId::generate("chunkset_").unwrap();
    let source_id = StableId::generate("src_").unwrap().as_str().to_string();
    let page_id = StableId::generate("page_").unwrap().as_str().to_string();
    let assertion_id = StableId::generate("as_").unwrap().as_str().to_string();
    let candidate_id = StableId::generate("cad_").unwrap().as_str().to_string();
    let extraction_id = StableId::generate("extr_").unwrap().as_str().to_string();
    let markdown = format!("# Raft\n\n{query} after the change.\n");
    let manifest = ChunkSetManifest::new(
        &raw_id,
        &raw_id,
        &chunk_set,
        &markdown,
        "2026-12-15T00:00:00Z",
    )
    .unwrap();
    system.store.save_chunk_set(&manifest).unwrap();
    system
        .store
        .upsert_authoritative_raw(&RawRecord {
            raw_id: raw_id.clone(),
            original_filename: "raft.md".to_string(),
            origin: RawOrigin {
                kind: "obsidian_clip".to_string(),
                local_relative_path: None,
            },
            content_sha256: manifest.source_sha256.clone(),
            size_bytes: markdown.len() as u64,
            captured_at: "2026-12-15T00:00:00Z".to_string(),
            lifecycle: "active".to_string(),
            upload_state: "uploaded".to_string(),
            storage_key: format!("raw/{}", manifest.source_sha256),
            deduplication_state: "canonical".to_string(),
            manifest_committed: true,
        })
        .unwrap();
    let chunk = manifest.chunks[0].clone();
    let source = SourceRecord {
        source_id: source_id.clone(),
        sensitivity: llmcorpus_core::Sensitivity::LocalOnly,
        original_raw_id: raw_id.clone(),
        readable_raw_id: raw_id.clone(),
        chunk_set_id: chunk_set.as_str().to_string(),
        title: "Raft Evidence".to_string(),
        lifecycle_status: "active".to_string(),
        extraction_status: "completed".to_string(),
        extraction_record_id: extraction_id,
        summary: format!("A governed summary: {query}."),
        key_points: vec![query.to_string()],
        structure: "One heading and one paragraph.".to_string(),
        candidate_assertions: Vec::new(),
        candidate_relationships: Vec::new(),
        candidate_classifications: vec!["technical-reference".to_string()],
        candidate_area_hints: Vec::new(),
        candidate_topic_hints: Vec::new(),
        primary_area_id: None,
        topics: Vec::new(),
        created_at: "2026-12-15T00:00:00Z".to_string(),
        updated_at: "2026-12-15T00:00:00Z".to_string(),
    };
    std::fs::write(
        system
            .repository
            .join("sources")
            .join(format!("{source_id}.md")),
        render_source_page(&source),
    )
    .unwrap();
    let mut page = WikiPageDocument::new(
        page_id.clone(),
        "Raft Page",
        format!("A bounded summary: {query}."),
        llmcorpus_core::Sensitivity::LocalOnly,
        "2026-12-15T00:00:00Z",
    );
    page.assertions.push(AssertionBlock {
        assertion_id: assertion_id.clone(),
        label: "Raft assertion".to_string(),
        text: format!("{query} after the change."),
        candidate_id: Some(candidate_id),
        source_id: Some(source_id),
        status: "active".to_string(),
        evidence_chunk_ids: vec![chunk.chunk_id.clone()],
    });
    page.sources.push(WikiPageSource {
        source_id: source.source_id.clone(),
        title: source.title.clone(),
    });
    std::fs::write(
        system.repository.join("wiki").join(format!("{page_id}.md")),
        render_wiki_page(&page),
    )
    .unwrap();
    let knowledge = llmcorpus_core::KnowledgeIndex::new(&system.repository, system.store.clone());
    knowledge.rebuild().unwrap();
    assertion_id
}

fn service(system: &TestSystem, content: &'static str) -> QueryService {
    QueryService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        Arc::new(StaticModel { content }),
    )
    .unwrap()
}

fn sufficient_response() -> &'static str {
    r#"{"answer_markdown":"Leader election was introduced.","citation_ids":[1],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}"#
}

struct HashMutator {
    runtime_home: PathBuf,
}

#[async_trait::async_trait]
impl QueryModelClient for HashMutator {
    async fn complete(
        &self,
        _prompt: &str,
        _max_output_tokens: u32,
    ) -> Result<llmcorpus_core::QueryModelResponse, anyhow::Error> {
        let connection = rusqlite::Connection::open(self.runtime_home.join("index.sqlite3"))?;
        let changed = connection.execute(
            "UPDATE chunks SET text = 'tampered after bundle capture' WHERE text != 'tampered after bundle capture'",
            [],
        )?;
        anyhow::ensure!(changed > 0, "mutated {changed} chunks");
        let value: Value = serde_json::from_str(sufficient_response())?;
        Ok(serde_json::from_value(value)?)
    }
}

#[tokio::test]
async fn answers_with_valid_citations_and_audits_every_tool() {
    let system = test_system();
    let assertion_id = write_corpus(&system, "Leaders are elected");
    let git_status = || {
        std::process::Command::new("git")
            .args(["status", "--porcelain"])
            .current_dir(&system.repository)
            .output()
            .unwrap()
            .stdout
    };
    let status_before_query = git_status();
    let query_service = service(&system, sufficient_response());
    let run = query_service
        .run(QueryRequest::new("Leaders are elected", None))
        .await
        .unwrap();

    assert_eq!(run.state, "answered");
    assert!(!run.insufficient_evidence);
    let citation = &run.citations[0];
    assert_eq!(citation.assertion_id, assertion_id);
    assert!(!citation.original_raw_id.is_empty());
    assert_eq!(run.token_usage.total_tokens, 15);
    assert!(run.evidence_bundle.iter().all(|record| {
        record["input_sha256"]
            .as_str()
            .is_some_and(|hash| hash.starts_with("sha256:"))
            && record["result_sha256"]
                .as_str()
                .is_some_and(|hash| hash.starts_with("sha256:"))
    }));
    assert!(!run.tool_invocations.is_empty());
    assert!(run.tool_invocations.iter().all(|invocation| {
        invocation.run_id == run.run_id
            && !invocation.argument_summary.is_empty()
            && !invocation.result_sha256.is_empty()
            && invocation.duration_ms <= 1_000
            && invocation.grant_id.starts_with("grant_")
            && invocation.authorization_mode == "internal_read_only"
            && !invocation.capability.is_empty()
    }));
    assert!(run.grant_id.starts_with("grant_"));
    assert!(run.tool_invocations.iter().any(|invocation| {
        invocation.tool_name == "get_session_context" || invocation.tool_name == "search"
    }));
    assert!(
        run.tool_invocations
            .iter()
            .any(|invocation| invocation.tool_name == "inspect_chunk")
    );
    assert_eq!(git_status(), status_before_query);
}

#[tokio::test]
async fn rejects_a_citation_outside_the_run_bundle() {
    let system = test_system();
    write_corpus(&system, "Leaders are elected");
    let query_service = service(
        &system,
        r#"{"answer_markdown":"Unsupported answer.","citation_ids":[99],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}"#,
    );
    let run = query_service
        .run(QueryRequest::new("Leaders are elected", None))
        .await
        .unwrap();
    assert_eq!(run.state, "citation_validation_failed");
    assert_eq!(run.answer_markdown, None);
    assert_eq!(
        run.error.as_deref(),
        Some("citation 99 is outside the Evidence Bundle")
    );
}

#[tokio::test]
async fn reports_insufficient_evidence_without_a_factual_answer() {
    let system = test_system();
    write_corpus(&system, "Leaders are elected");
    let query_service = service(&system, sufficient_response());
    let run = query_service
        .run(QueryRequest::new("unrelated quantum router", None))
        .await
        .unwrap();
    assert_eq!(run.state, "answered");
    assert!(run.insufficient_evidence);
    assert_eq!(run.answer_markdown, None);
    assert!(run.citations.is_empty());
    assert!(run.attempted_retrieval.object_ids.is_empty());
    assert!(
        run.tool_invocations
            .iter()
            .any(|invocation| invocation.tool_name == "search")
    );
}

#[tokio::test]
async fn denies_disabled_registry_tools_without_executing_them() {
    let system = test_system();
    let query_service = service(&system, sufficient_response());
    for tool in [
        QueryTool::WebFetch,
        QueryTool::ReadLocalFile,
        QueryTool::ReadUserUpload,
    ] {
        let result = query_service
            .execute_tool_for_test(tool, "https://example.test")
            .await;
        assert_eq!(result.state, "denied");
        assert_eq!(result.error.as_deref(), Some("tool is disabled"));
    }
}

#[tokio::test]
async fn rejects_a_bundle_citation_when_its_chunk_hash_changes() {
    let system = test_system();
    write_corpus(&system, "Leaders are elected");
    let query_service = QueryService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        Arc::new(HashMutator {
            runtime_home: system.config.runtime.home.clone(),
        }),
    )
    .unwrap();
    let run = query_service
        .run(QueryRequest::new("Leaders are elected", None))
        .await
        .unwrap();
    assert_eq!(run.state, "citation_validation_failed");
    assert_eq!(run.answer_markdown, None);
    assert!(
        run.error
            .as_deref()
            .is_some_and(|error| error.contains("hash"))
    );
}

#[tokio::test]
async fn stops_before_exceeding_the_configured_tool_call_limit() {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &workspace.path().join("runtime")).unwrap();
    let mut config = Config::load(&repository).unwrap();
    config.query_agent.max_tool_calls = 1;
    config.query_agent.tool_timeout_seconds = 1;
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    let query_service = QueryService::new(
        repository.clone(),
        config,
        store,
        Arc::new(StaticModel {
            content: sufficient_response(),
        }),
    )
    .unwrap();
    let run = query_service
        .run(QueryRequest::new(
            "Leaders are elected",
            Some("session-1".into()),
        ))
        .await
        .unwrap();
    assert_eq!(run.state, "limit_exceeded");
    assert_eq!(run.tool_invocations.len(), 2);
    assert_eq!(run.tool_invocations[0].tool_name, "get_session_context");
    assert_eq!(run.tool_invocations[0].state, "success");
    assert_eq!(run.tool_invocations[1].tool_name, "search");
    assert_eq!(run.tool_invocations[1].state, "limit_exceeded");
}

#[tokio::test]
async fn enforces_the_per_result_size_limit() {
    let mut system = test_system();
    system.config.query_agent.result_size_bytes = 1;
    write_corpus(&system, "Leaders are elected");
    let query_service = service(&system, sufficient_response());
    let run = query_service
        .run(QueryRequest::new("Leaders are elected", None))
        .await
        .unwrap();
    assert_eq!(run.state, "limit_exceeded");
    assert!(run.tool_invocations.iter().any(|invocation| {
        invocation.state == "limit_exceeded" && invocation.tool_name == "search"
    }));
}

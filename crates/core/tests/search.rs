use std::{fs, path::PathBuf, time::Instant};

use llmcorpus_core::{
    AssertionBlock, ChunkSetManifest, Config, KnowledgeIndex, RawOrigin, RawRecord, ReadingService,
    RuntimeStore, SearchQuery, SourceRecord, StableId, WikiPageDocument, WikiPageSource,
    initialize_repository, parse_wiki_page, render_source_page, render_wiki_page,
};
use serde_json::Value;
use tempfile::TempDir;

#[derive(serde::Serialize)]
struct PerformanceBaseline {
    fixture_source_count: usize,
    query_count: usize,
    p50_seconds: f64,
    p95_seconds: f64,
    p99_seconds: f64,
    measured_at: String,
    machine_platform: String,
    logical_cpus: usize,
}

struct TestSystem {
    _workspace: TempDir,
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
}

fn test_system() -> TestSystem {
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
    TestSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

/// Writes one Raw, its Chunk Set, a Source Page, and a Wiki Page with one Assertion.
fn write_corpus(system: &TestSystem, name: &str, page_status: &str, sensitivity: &str) -> String {
    let raw_id = StableId::generate("raw_").unwrap().as_str().to_string();
    let chunk_set = StableId::generate("chunkset_").unwrap();
    let chunk_set_id = chunk_set.as_str().to_string();
    let source_id = StableId::generate("src_").unwrap().as_str().to_string();
    let page_id = StableId::generate("page_").unwrap().as_str().to_string();
    let assertion_id = StableId::generate("as_").unwrap().as_str().to_string();
    let candidate_id = StableId::generate("cad_").unwrap().as_str().to_string();
    let extraction_id = StableId::generate("extr_").unwrap().as_str().to_string();
    let markdown = format!("# {name}\n\nFirst evidence about {name}.\n");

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
            original_filename: format!("{name}.md"),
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
    let chunk = &manifest.chunks[0];

    let source = SourceRecord {
        source_id: source_id.clone(),
        sensitivity: llmcorpus_core::Sensitivity::LocalOnly,
        original_raw_id: raw_id.clone(),
        readable_raw_id: raw_id.clone(),
        chunk_set_id: chunk_set_id.clone(),
        title: format!("{name} Evidence"),
        lifecycle_status: "active".to_string(),
        extraction_status: "completed".to_string(),
        extraction_record_id: extraction_id.clone(),
        summary: format!("A governed summary about {name}."),
        key_points: vec![format!("A stable key point about {name}.")],
        structure: "One heading and one paragraph.".to_string(),
        candidate_assertions: vec![llmcorpus_core::CandidateAssertion {
            candidate_id: candidate_id.clone(),
            text: format!("First evidence about {name}."),
            confidence: 0.9,
            classification: "claim".to_string(),
            citations: vec![llmcorpus_core::CitationReference {
                chunk_set_id: chunk_set_id.clone(),
                chunk_id: chunk.chunk_id.clone(),
                content_sha256: chunk.content_sha256.clone(),
            }],
            extraction_record_id: extraction_id.clone(),
            lifecycle_status: "accepted".to_string(),
            promoted_assertion_id: Some(assertion_id.clone()),
        }],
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
        format!("{name} Page"),
        format!("A bounded summary about {name}."),
        llmcorpus_core::Sensitivity::LocalOnly,
        "2026-12-15T00:00:00Z",
    );
    page.frontmatter.status = page_status.to_string();
    page.frontmatter.sensitivity = match sensitivity {
        "public" => llmcorpus_core::Sensitivity::Public,
        "private" => llmcorpus_core::Sensitivity::Private,
        _ => llmcorpus_core::Sensitivity::LocalOnly,
    };
    page.assertions.push(AssertionBlock {
        assertion_id: assertion_id.clone(),
        label: format!("{name} assertion"),
        text: format!("First evidence about {name}."),
        candidate_id: Some(candidate_id.clone()),
        source_id: Some(source_id.clone()),
        status: "active".to_string(),
        evidence_chunk_ids: vec![chunk.chunk_id.clone()],
    });
    page.sources.push(WikiPageSource {
        source_id: source_id.clone(),
        title: format!("{name} Evidence"),
    });
    std::fs::write(
        system.repository.join("wiki").join(format!("{page_id}.md")),
        render_wiki_page(&page),
    )
    .unwrap();
    page_id
}

fn rebuild(system: &TestSystem) {
    let index = KnowledgeIndex::new(&system.repository, system.store.clone());
    index.rebuild().unwrap();
}

#[test]
fn search_returns_assertion_hits_grouped_by_the_canonical_page() {
    let system = test_system();
    let page_id = write_corpus(&system, "Raft", "active", "local-only");
    rebuild(&system);

    let query = SearchQuery::new("Raft", llmcorpus_core::Sensitivity::LocalOnly);
    let results = system.store.search(&query).unwrap();
    assert!(results.total > 0, "results: {results:?}");
    let group = results
        .groups
        .iter()
        .find(|group| group.page_id.as_deref() == Some(page_id.as_str()))
        .expect("the canonical page groups the hit");
    assert_eq!(group.title, "Raft Page");
    let hit = group
        .hits
        .iter()
        .find(|hit| hit.object_type == "assertion")
        .unwrap();
    assert!(hit.assertion_id.is_some());
    assert!(hit.snippet.contains("Raft"), "snippet: {}", hit.snippet);
    assert!(hit.score < 0.0, "score: {}", hit.score);
    assert_eq!(hit.lifecycle_status, "active");
    assert_eq!(hit.sensitivity, llmcorpus_core::Sensitivity::LocalOnly);
    assert_eq!(hit.evidence_chunk_ids.len(), 1);
}

#[test]
fn search_excludes_lifecycle_and_sensitivity_content() {
    let system = test_system();
    write_corpus(&system, "Draft", "draft", "local-only");
    write_corpus(&system, "Retired", "retired", "local-only");
    write_corpus(&system, "Deprecated", "deprecated", "local-only");
    write_corpus(&system, "Public", "active", "public");
    write_corpus(&system, "Active", "active", "local-only");
    rebuild(&system);

    let local = SearchQuery::new("evidence", llmcorpus_core::Sensitivity::LocalOnly);
    let results = system.store.search(&local).unwrap();
    let titles = results
        .groups
        .iter()
        .map(|group| group.title.clone())
        .collect::<Vec<_>>();
    assert!(
        titles.iter().any(|title| title == "Active Page"),
        "{titles:?}"
    );
    assert!(
        titles.iter().any(|title| title == "Public Page"),
        "a local-only request sees every class: {titles:?}"
    );
    for excluded in ["Draft Page", "Retired Page", "Deprecated Page"] {
        assert!(!titles.iter().any(|title| title == excluded), "{titles:?}");
    }
    let hit_pages = results
        .groups
        .iter()
        .filter(|group| group.page_id.is_some())
        .map(|group| group.title.clone())
        .collect::<Vec<_>>();
    let mut sorted_pages = hit_pages.clone();
    sorted_pages.sort();
    assert_eq!(
        sorted_pages,
        vec!["Active Page".to_string(), "Public Page".to_string()],
        "{hit_pages:?}"
    );

    let private = SearchQuery::new("evidence", llmcorpus_core::Sensitivity::Private);
    let results = system.store.search(&private).unwrap();
    let titles = results
        .groups
        .iter()
        .map(|group| group.title.clone())
        .collect::<Vec<_>>();
    assert!(
        titles.iter().any(|title| title == "Public Page"),
        "a private request sees public content: {titles:?}"
    );
    assert!(
        !titles.iter().any(|title| title == "Active Page"),
        "a private request excludes local-only content: {titles:?}"
    );

    let public = SearchQuery::new("evidence", llmcorpus_core::Sensitivity::Public);
    let results = system.store.search(&public).unwrap();
    let titles = results
        .groups
        .iter()
        .map(|group| group.title.clone())
        .collect::<Vec<_>>();
    assert!(
        titles.iter().any(|title| title == "Public Page"),
        "a public request sees public content: {titles:?}"
    );
    assert!(
        !titles.iter().any(|title| title == "Active Page"),
        "a public request excludes local-only content: {titles:?}"
    );

    let statuses = SearchQuery {
        statuses: vec!["draft".to_string()],
        ..SearchQuery::new("evidence", llmcorpus_core::Sensitivity::LocalOnly)
    };
    let results = system.store.search(&statuses).unwrap();
    let titles = results
        .groups
        .iter()
        .map(|group| group.title.clone())
        .collect::<Vec<_>>();
    assert_eq!(titles, vec!["Draft Page".to_string()], "{titles:?}");
}

#[test]
fn read_views_expose_citation_anchors_and_reverse_lineage() {
    let system = test_system();
    let page_id = write_corpus(&system, "Raft", "active", "local-only");
    rebuild(&system);
    let reading = ReadingService::new(&system.repository, system.store.clone());

    let page = reading.page(&page_id).unwrap().unwrap();
    assert_eq!(page.page_id, page_id);
    assert_eq!(page.assertions.len(), 1);
    assert_eq!(page.sources.len(), 1);
    let assertion = &page.assertions[0];
    assert_eq!(assertion.citations.len(), 1);
    assert!(assertion.citations[0].resolves);
    assert!(assertion.citations[0].chunk_set_id.is_some());
    assert_eq!(assertion.lineage.len(), 1);
    let lineage = &assertion.lineage[0];
    let original_raw = lineage.original_raw.as_ref().unwrap();
    let readable_raw = lineage.readable_raw.as_ref().unwrap();
    assert_eq!(original_raw.raw_id, readable_raw.raw_id);
    assert_eq!(
        original_raw.manifest_path,
        format!("raw/{}.yaml", original_raw.raw_id)
    );
    assert!(original_raw.content_sha256.len() == 64);

    let chunk_id = assertion.citations[0].chunk_id.clone();
    let chunk = reading.chunk(&chunk_id).unwrap().unwrap();
    assert_eq!(chunk.chunk_id, chunk_id);
    assert!(chunk.lineage.is_some());

    let assertion_id = assertion.assertion_id.clone();
    let direct = reading.assertion(&assertion_id).unwrap().unwrap();
    assert_eq!(direct.page_id, page_id);
    assert_eq!(direct.citations.len(), 1);

    let object = reading.object(&page_id).unwrap().unwrap();
    assert_eq!(object.object_type, "wiki_page");
    assert!(object.page.is_some());
}

#[test]
fn one_assertion_resolves_to_one_canonical_page() {
    let system = test_system();
    let page_id = write_corpus(&system, "Raft", "active", "local-only");
    rebuild(&system);
    let reading = ReadingService::new(&system.repository, system.store.clone());
    let page = reading.page(&page_id).unwrap().unwrap();
    let assertion_id = page.assertions[0].assertion_id.clone();
    let view = reading.assertion(&assertion_id).unwrap().unwrap();
    assert_eq!(view.page_id, page_id);
    let document = parse_wiki_page(&page.markdown).unwrap();
    let owners = document
        .assertions
        .iter()
        .filter(|assertion| assertion.assertion_id == assertion_id)
        .count();
    assert_eq!(owners, 1);
}

#[test]
fn rebuilding_the_derived_index_preserves_search_and_object_lookup() {
    let system = test_system();
    let page_id = write_corpus(&system, "Raft", "active", "local-only");
    rebuild(&system);
    let query = SearchQuery::new("Raft", llmcorpus_core::Sensitivity::LocalOnly);
    let before = system.store.search(&query).unwrap();
    let reading = ReadingService::new(&system.repository, system.store.clone());
    let page_before = reading.page(&page_id).unwrap().unwrap();

    drop(system.store.clone());
    std::fs::remove_file(system.config.runtime.home.join("index.sqlite3")).unwrap();
    std::fs::remove_file(system.config.runtime.home.join("index.sqlite3-wal")).ok();
    std::fs::remove_file(system.config.runtime.home.join("index.sqlite3-shm")).ok();
    let store = RuntimeStore::open(&system.config.runtime.home).unwrap();
    let index = KnowledgeIndex::new(&system.repository, store.clone());
    let report = index.rebuild().unwrap();
    assert_eq!(report.wiki_page_count, 1);
    assert_eq!(report.assertion_count, 1);
    assert!(report.search_document_count >= 3);

    let after = store.search(&query).unwrap();
    assert_eq!(before.total, after.total);
    assert_eq!(
        before
            .groups
            .iter()
            .map(|group| group.group_id.clone())
            .collect::<Vec<_>>(),
        after
            .groups
            .iter()
            .map(|group| group.group_id.clone())
            .collect::<Vec<_>>()
    );
    let reading = ReadingService::new(&system.repository, store.clone());
    let page_after = reading.page(&page_id).unwrap().unwrap();
    assert_eq!(page_before.page_id, page_after.page_id);
    assert_eq!(page_before.assertions.len(), page_after.assertions.len());
    assert_eq!(page_before.markdown, page_after.markdown);
}

#[test]
fn a_hundred_source_fixture_keeps_the_search_latency_under_two_seconds() {
    let system = test_system();
    for index in 0..100 {
        write_corpus(&system, &format!("Topic{index:03}"), "active", "local-only");
    }
    rebuild(&system);
    let queries = [
        "Topic001",
        "evidence",
        "Topic050",
        "bounded summary",
        "Topic099",
    ];
    let mut samples = Vec::new();
    for _ in 0..4 {
        for query in queries {
            let started = Instant::now();
            let results = system
                .store
                .search(&SearchQuery::new(
                    query,
                    llmcorpus_core::Sensitivity::LocalOnly,
                ))
                .unwrap();
            samples.push(started.elapsed().as_secs_f64());
            assert!(results.total > 0, "the fixture answers {query}");
        }
    }
    samples.sort_by(|left, right| left.partial_cmp(right).unwrap());
    let percentile = |share: f64| {
        let index = ((samples.len() as f64 - 1.0) * share).round() as usize;
        samples[index]
    };
    let p50 = percentile(0.5);
    let p95 = percentile(0.95);
    let p99 = percentile(0.99);
    println!(
        "search latency over {} queries: P50 {p50:.3}s P95 {p95:.3}s P99 {p99:.3}s",
        samples.len()
    );
    let baseline_directory =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/performance");
    fs::create_dir_all(&baseline_directory).unwrap();
    let baseline_directory = baseline_directory.canonicalize().unwrap();
    let baseline = PerformanceBaseline {
        fixture_source_count: 100,
        query_count: samples.len(),
        p50_seconds: p50,
        p95_seconds: p95,
        p99_seconds: p99,
        measured_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        machine_platform: format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH),
        logical_cpus: std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or_default(),
    };
    let baseline_path = baseline_directory.join("search-baseline.json");
    fs::write(
        &baseline_path,
        serde_json::to_vec_pretty(&baseline).unwrap(),
    )
    .unwrap();
    let recorded: Value =
        serde_json::from_str(&fs::read_to_string(&baseline_path).unwrap()).unwrap();
    assert_eq!(recorded["fixture_source_count"], 100);
    assert_eq!(recorded["query_count"], samples.len());
    assert_eq!(recorded["machine_platform"], baseline.machine_platform);
    assert!(recorded["logical_cpus"].as_u64().unwrap() > 0);
    assert!(recorded["p95_seconds"].as_f64().is_some());
    assert!(
        p95 < 2.0,
        "the search P95 must stay below two seconds: {p95:.3}s"
    );
}

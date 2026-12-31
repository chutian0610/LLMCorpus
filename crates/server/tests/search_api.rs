use std::{sync::Arc, time::Instant};

use axum::{
    Json,
    http::{Request, StatusCode},
};
use llmcorpus_core::{
    AssertionBlock, CandidateAreaHint, ChunkSetManifest, CitationReference, Config,
    ExtractionService, FeedbackService, IngestionModelClient, MemoryStorage,
    ModelCompletionRequest, ModelCompletionResponse, ModelUsage, ProposalService, QueryModelClient,
    QueryModelResponse, QueryService, QueryTokenUsage, RawBlobStorage, RawIngestionService,
    RawOrigin, RawRecord, RuntimeStore, SourceRecord, StableId, WikiPageDocument, WikiPageSource,
    initialize_repository, render_source_page, render_wiki_page,
};
use llmcorpus_server::{
    AUTHORIZATION_PREFIX, QueryRouterServices, assets::FrontendAssets,
    create_router_with_extraction, create_router_with_query,
};
use serde_json::Value;
use tempfile::TempDir;
use tower::ServiceExt;

struct TestModelClient;

impl IngestionModelClient for TestModelClient {
    fn complete(
        &self,
        _request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        Ok(ModelCompletionResponse {
            content: "{}".to_string(),
            response_text: "{}".to_string(),
            usage: ModelUsage {
                prompt_tokens: 1,
                completion_tokens: 1,
                total_tokens: 2,
            },
        })
    }
}

struct TestQueryModelClient {
    observed_output_limit: Arc<std::sync::atomic::AtomicU32>,
}

struct TestFeedbackModelClient {
    candidate: bool,
}

impl IngestionModelClient for TestFeedbackModelClient {
    fn complete(
        &self,
        _request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        let content = if self.candidate {
            serde_json::json!({
                "action": "new_claim",
                "candidate_assertion": {
                    "text": "Feedback can add a governed new claim candidate.",
                    "classification": "claim",
                    "confidence": 0.8,
                    "citation_id": 1
                },
                "scope_warning": null
            })
        } else {
            serde_json::json!({
                "action": "scope_issue",
                "scope_warning": "The feedback identifies a missing source scope."
            })
        };
        let content = content.to_string();
        Ok(ModelCompletionResponse {
            response_text: content.clone(),
            content,
            usage: ModelUsage {
                prompt_tokens: 11,
                completion_tokens: 4,
                total_tokens: 15,
            },
        })
    }
}

#[async_trait::async_trait]
impl QueryModelClient for TestQueryModelClient {
    async fn complete(
        &self,
        _prompt: &str,
        max_output_tokens: u32,
    ) -> Result<QueryModelResponse, anyhow::Error> {
        self.observed_output_limit
            .store(max_output_tokens, std::sync::atomic::Ordering::SeqCst);
        Ok(QueryModelResponse {
            answer_markdown: "The governed evidence supports the answer.".to_string(),
            citation_ids: vec![1],
            usage: QueryTokenUsage {
                prompt_tokens: 5,
                completion_tokens: 2,
                total_tokens: 7,
            },
        })
    }
}

struct TestSystem {
    _workspace: TempDir,
    repository: std::path::PathBuf,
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

fn write_corpus(system: &TestSystem, name: &str) -> (String, String, String) {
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
    let chunk = manifest.chunks[0].clone();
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
    (page_id, assertion_id, chunk.chunk_id)
}

fn app(system: &TestSystem, token: &str) -> axum::Router {
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = Arc::new(RawIngestionService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        storage,
    ));
    create_router_with_extraction(
        system.config.clone(),
        system.repository.clone(),
        token.to_string(),
        system.store.clone(),
        ingestion,
        Arc::new(ExtractionService::new(
            system.repository.clone(),
            system.config.clone(),
            system.store.clone(),
            Arc::new(TestModelClient),
        )),
        Arc::new(ProposalService::new(
            system.repository.clone(),
            system.config.clone(),
            system.store.clone(),
        )),
    )
}

fn add_area_hint(system: &TestSystem, title: &str) -> (String, String) {
    let mut source = system.store.list_sources().unwrap().remove(0);
    let chunk = system
        .store
        .chunks_for_set(&source.chunk_set_id)
        .unwrap()
        .remove(0);
    let candidate_area_id = StableId::generate("carea_").unwrap().as_str().to_string();
    source.candidate_area_hints.push(CandidateAreaHint {
        candidate_area_id: candidate_area_id.clone(),
        title: title.to_string(),
        aliases: vec!["Distribution".to_string()],
        confidence: 0.8,
        inclusion_criteria: "Evidence about consensus or replication.".to_string(),
        citations: vec![CitationReference {
            chunk_set_id: chunk.chunk_set_id,
            chunk_id: chunk.chunk_id,
            content_sha256: chunk.content_sha256,
        }],
        extraction_record_id: source.extraction_record_id.clone(),
        lifecycle_status: "new".to_string(),
        promoted_area_id: None,
    });
    std::fs::write(
        system
            .repository
            .join("sources")
            .join(format!("{}.md", source.source_id)),
        render_source_page(&source),
    )
    .unwrap();
    system.store.save_source(&source).unwrap();
    (candidate_area_id, source.source_id)
}

fn query_app(
    system: &TestSystem,
    token: &str,
    observed_output_limit: Arc<std::sync::atomic::AtomicU32>,
) -> axum::Router {
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = Arc::new(RawIngestionService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        storage,
    ));
    let query = Arc::new(
        QueryService::new(
            system.repository.clone(),
            system.config.clone(),
            system.store.clone(),
            Arc::new(TestQueryModelClient {
                observed_output_limit,
            }),
        )
        .unwrap(),
    );
    create_router_with_query(
        system.config.clone(),
        system.repository.clone(),
        token.to_string(),
        system.store.clone(),
        ingestion,
        QueryRouterServices {
            extraction: Arc::new(ExtractionService::new(
                system.repository.clone(),
                system.config.clone(),
                system.store.clone(),
                Arc::new(TestModelClient),
            )),
            proposal_service: Arc::new(ProposalService::new(
                system.repository.clone(),
                system.config.clone(),
                system.store.clone(),
            )),
            query,
            feedback: Arc::new(FeedbackService::new(
                system.repository.clone(),
                system.config.clone(),
                system.store.clone(),
                Arc::new(ProposalService::new(
                    system.repository.clone(),
                    system.config.clone(),
                    system.store.clone(),
                )),
                Arc::new(TestFeedbackModelClient { candidate: false }),
            )),
        },
        FrontendAssets::resolve(),
    )
}

fn feedback_app(system: &TestSystem, token: &str, candidate: bool) -> axum::Router {
    let storage: Arc<dyn RawBlobStorage> = Arc::new(MemoryStorage::new());
    let ingestion = Arc::new(RawIngestionService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
        storage,
    ));
    let proposal_service = Arc::new(ProposalService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
    ));
    let query = Arc::new(
        QueryService::new(
            system.repository.clone(),
            system.config.clone(),
            system.store.clone(),
            Arc::new(TestQueryModelClient {
                observed_output_limit: Arc::new(std::sync::atomic::AtomicU32::new(0)),
            }),
        )
        .unwrap(),
    );
    create_router_with_query(
        system.config.clone(),
        system.repository.clone(),
        token.to_string(),
        system.store.clone(),
        ingestion,
        QueryRouterServices {
            extraction: Arc::new(ExtractionService::new(
                system.repository.clone(),
                system.config.clone(),
                system.store.clone(),
                Arc::new(TestModelClient),
            )),
            proposal_service: proposal_service.clone(),
            query,
            feedback: Arc::new(FeedbackService::new(
                system.repository.clone(),
                system.config.clone(),
                system.store.clone(),
                proposal_service,
                Arc::new(TestFeedbackModelClient { candidate }),
            )),
        },
        FrontendAssets::resolve(),
    )
}

#[tokio::test]
async fn the_search_endpoint_returns_grouped_hits_with_evidence() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (page_id, _, _) = write_corpus(&system, "Raft");
    let app = app(&system, &token);
    let rebuild = request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
    assert_eq!(rebuild.0, StatusCode::OK);

    let response = request(
        app.clone(),
        "GET",
        "/api/v1/search?q=Raft&max_sensitivity=local-only",
        &token,
        None,
    )
    .await;
    assert_eq!(response.0, StatusCode::OK);
    let payload: Value = serde_json::from_slice(&response.1).unwrap();
    assert_eq!(payload["data"]["mode"], "grouped");
    assert!(payload["data"]["total"].as_u64().unwrap() > 0);
    let groups = payload["data"]["groups"].as_array().unwrap();
    let group = groups
        .iter()
        .find(|group| group["page_id"] == page_id.as_str())
        .expect("the canonical page groups the hit");
    assert_eq!(group["title"], "Raft Page");
    let hit = group["hits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|hit| hit["object_type"] == "assertion")
        .unwrap();
    assert!(hit["assertion_id"].as_str().unwrap().starts_with("as_"));
    assert!(hit["snippet"].as_str().unwrap().contains("Raft"));
    assert!(hit["score"].as_f64().is_some());
    assert_eq!(hit["lifecycle_status"], "active");
    assert_eq!(hit["sensitivity"], "local-only");
    assert_eq!(
        hit["evidence_chunk_ids"].as_array().unwrap().len(),
        1,
        "the hit carries its evidence anchors"
    );
}

#[tokio::test]
async fn areas_separate_candidate_hints_from_confirmed_area_pages() {
    let system = test_system();
    let token = "local-secret".to_string();
    let _ = write_corpus(&system, "Raft");
    let app = app(&system, &token);
    let rebuild = request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
    assert_eq!(rebuild.0, StatusCode::OK);
    let (candidate_area_id, source_id) = add_area_hint(&system, "Distributed Systems");
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;

    let before = request(app.clone(), "GET", "/api/v1/areas", &token, None).await;
    assert_eq!(before.0, StatusCode::OK);
    let before: Value = serde_json::from_slice(&before.1).unwrap();
    assert_eq!(before["data"]["areas"].as_array().unwrap().len(), 0);
    assert_eq!(
        before["data"]["candidate_areas"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        before["data"]["candidate_areas"][0]["record_type"]
            .as_str()
            .unwrap_or("candidate"),
        "candidate"
    );
    assert_eq!(
        before["data"]["candidate_areas"][0]["source_id"],
        source_id.as_str()
    );

    let created = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(serde_json::json!({
            "kind": "candidate_area_promotion",
            "candidate_area_id": candidate_area_id,
            "actor": "local-user"
        }))),
    )
    .await;
    assert_eq!(created.0, StatusCode::CREATED);
    let created: Value = serde_json::from_slice(&created.1).unwrap();
    let proposal_id = created["data"]["proposal_id"].as_str().unwrap().to_string();
    assert_eq!(created["data"]["kind"], "candidate_area_promotion");

    let approved = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{proposal_id}/approve"),
        &token,
        Some(Json(serde_json::json!({"actor": "reviewer"}))),
    )
    .await;
    assert_eq!(approved.0, StatusCode::OK);
    let approved: Value = serde_json::from_slice(&approved.1).unwrap();
    let area_id = approved["data"]["object_id"].as_str().unwrap().to_string();
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;

    let after = request(app.clone(), "GET", "/api/v1/areas", &token, None).await;
    let after: Value = serde_json::from_slice(&after.1).unwrap();
    assert_eq!(after["data"]["areas"].as_array().unwrap().len(), 1);
    assert_eq!(
        after["data"]["areas"][0]["record_type"]
            .as_str()
            .unwrap_or("confirmed"),
        "confirmed"
    );
    assert_eq!(
        after["data"]["candidate_areas"][0]["lifecycle_status"],
        "accepted"
    );
    assert_eq!(
        after["data"]["candidate_areas"][0]["promoted_area_id"],
        area_id.as_str()
    );

    let detail = request(
        app.clone(),
        "GET",
        &format!("/api/v1/areas/{area_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(detail.0, StatusCode::OK);
    let detail: Value = serde_json::from_slice(&detail.1).unwrap();
    assert_eq!(detail["data"]["title"], "Distributed Systems");
    assert_eq!(detail["data"]["aliases"].as_array().unwrap().len(), 1);
    assert!(detail["data"]["inclusion_criteria"].is_string());
    assert_eq!(
        detail["data"]["candidate_lineage"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let assigned = request(
        app.clone(),
        "POST",
        "/api/v1/proposals",
        &token,
        Some(Json(serde_json::json!({
            "kind": "area_assignment",
            "object_id": source_id,
            "primary_area_id": area_id,
            "topics": ["consensus", "replication"],
            "actor": "local-user"
        }))),
    )
    .await;
    assert_eq!(assigned.0, StatusCode::CREATED);
    let assigned: Value = serde_json::from_slice(&assigned.1).unwrap();
    let assignment_id = assigned["data"]["proposal_id"]
        .as_str()
        .unwrap()
        .to_string();
    let applied = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{assignment_id}/approve"),
        &token,
        Some(Json(serde_json::json!({"actor": "reviewer"}))),
    )
    .await;
    assert_eq!(applied.0, StatusCode::OK);
    let source = request(
        app.clone(),
        "GET",
        &format!("/api/v1/sources/{source_id}"),
        &token,
        None,
    )
    .await;
    let source: Value = serde_json::from_slice(&source.1).unwrap();
    let applied: Value = serde_json::from_slice(&applied.1).unwrap();
    assert_eq!(applied["data"]["result"], "applied");
    assert_eq!(
        source["data"]["source"]["primary_area_id"],
        area_id.as_str()
    );
    assert_eq!(
        source["data"]["source"]["topics"].as_array().unwrap().len(),
        2
    );
}

#[tokio::test]
async fn the_read_endpoints_expose_citation_anchors_and_lineage() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (page_id, assertion_id, chunk_id) = write_corpus(&system, "Raft");
    let app = app(&system, &token);
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;

    let page = request(
        app.clone(),
        "GET",
        &format!("/api/v1/pages/{page_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(page.0, StatusCode::OK);
    let page: Value = serde_json::from_slice(&page.1).unwrap();
    assert_eq!(page["data"]["page_id"], page_id.as_str());
    assert_eq!(page["data"]["assertions"].as_array().unwrap().len(), 1);

    let assertion = request(
        app.clone(),
        "GET",
        &format!("/api/v1/assertions/{assertion_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(assertion.0, StatusCode::OK);
    let assertion: Value = serde_json::from_slice(&assertion.1).unwrap();
    assert_eq!(assertion["data"]["page_id"], page_id.as_str());
    let citation = &assertion["data"]["citations"][0];
    assert_eq!(citation["chunk_id"], chunk_id.as_str());
    assert!(citation["chunk_set_id"].as_str().is_some());
    assert_eq!(citation["resolves"], true);
    let lineage = &assertion["data"]["lineage"][0];
    assert!(
        lineage["original_raw"]["manifest_path"]
            .as_str()
            .unwrap()
            .starts_with("raw/")
    );
    assert_eq!(
        lineage["readable_raw"]["raw_id"],
        lineage["original_raw"]["raw_id"]
    );

    let chunk = request(
        app.clone(),
        "GET",
        &format!("/api/v1/chunks/{chunk_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(chunk.0, StatusCode::OK);
    let chunk: Value = serde_json::from_slice(&chunk.1).unwrap();
    assert_eq!(chunk["data"]["chunk_id"], chunk_id.as_str());
    assert!(chunk["data"]["lineage"]["original_raw"].is_object());

    let object = request(
        app.clone(),
        "GET",
        &format!("/api/v1/objects/{page_id}"),
        &token,
        None,
    )
    .await;
    assert_eq!(object.0, StatusCode::OK);
    let object: Value = serde_json::from_slice(&object.1).unwrap();
    assert_eq!(object["data"]["object_type"], "wiki_page");
    assert!(object["data"]["page"]["assertions"].is_array());
}

#[tokio::test]
async fn the_search_endpoint_keeps_the_api_latency_under_two_seconds() {
    let system = test_system();
    let token = "local-secret".to_string();
    for index in 0..100 {
        write_corpus(&system, &format!("Topic{index:03}"));
    }
    let app = app(&system, &token);
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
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
            let response = request(
                app.clone(),
                "GET",
                &format!("/api/v1/search?q={}", query.replace(' ', "%20")),
                &token,
                None,
            )
            .await;
            samples.push(started.elapsed().as_secs_f64());
            assert_eq!(response.0, StatusCode::OK);
            let payload: Value = serde_json::from_slice(&response.1).unwrap();
            assert!(payload["data"]["total"].as_u64().unwrap() > 0, "{query}");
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
        "search API latency over {} queries: P50 {p50:.3}s P95 {p95:.3}s P99 {p99:.3}s",
        samples.len()
    );
    assert!(
        p95 < 2.0,
        "the search API P95 must stay below two seconds: {p95:.3}s"
    );
}

#[tokio::test]
async fn the_search_endpoint_reports_missing_queries_and_unknown_objects() {
    let system = test_system();
    let token = "local-secret".to_string();
    let app = app(&system, &token);
    let empty = request(app.clone(), "GET", "/api/v1/search?q=", &token, None).await;
    assert_eq!(empty.0, StatusCode::BAD_REQUEST);
    let missing = request(
        app.clone(),
        "GET",
        "/api/v1/pages/page_01EXAMPLEULID00000000",
        &token,
        None,
    )
    .await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND);
    let unknown = request(
        app.clone(),
        "GET",
        "/api/v1/search?q=Raft&max_sensitivity=secret",
        &token,
        None,
    )
    .await;
    assert_eq!(unknown.0, StatusCode::BAD_REQUEST);
}

type RequestResponse = (StatusCode, axum::body::Bytes);

#[tokio::test]
async fn the_query_endpoint_returns_a_governed_evidence_bundle() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (_, _, _) = write_corpus(&system, "Raft");
    let observed_output_limit = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let app = query_app(&system, &token, observed_output_limit.clone());
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
    let response = request(
        app.clone(),
        "POST",
        "/api/v1/query",
        &token,
        Some(Json(serde_json::json!({
            "query": "Raft",
            "session_id": "session-1",
            "filters": {"max_sensitivity": "local-only"},
            "limits": {"search_results": 5, "max_tool_calls": 8, "max_output_tokens": 64}
        }))),
    )
    .await;
    assert_eq!(response.0, StatusCode::CREATED);
    let payload: Value = serde_json::from_slice(&response.1).unwrap();
    let run = &payload["data"];
    assert_eq!(run["state"], "answered");
    assert_eq!(run["insufficient_evidence"], false);
    assert_eq!(run["token_usage"]["total_tokens"], 7);
    assert_eq!(
        observed_output_limit.load(std::sync::atomic::Ordering::SeqCst),
        64
    );
    assert_eq!(run["citations"].as_array().unwrap().len(), 1);
    assert!(run["citations"][0]["original_raw_id"].as_str().is_some());
    let audits = run["tool_invocations"].as_array().unwrap();
    assert!(audits.iter().any(|audit| audit["tool_name"] == "search"));
    assert!(
        audits
            .iter()
            .any(|audit| audit["tool_name"] == "inspect_chunk")
    );
    assert!(audits.iter().all(|audit| audit["run_id"] == run["run_id"]));

    let stored = request(
        app,
        "GET",
        &format!("/api/v1/query/runs/{}", run["run_id"].as_str().unwrap()),
        &token,
        None,
    )
    .await;
    assert_eq!(stored.0, StatusCode::OK);
    let stored: Value = serde_json::from_slice(&stored.1).unwrap();
    assert_eq!(stored["data"]["run_id"], run["run_id"]);
}

async fn run_governed_query(app: axum::Router, token: &str) -> Value {
    let response = request(
        app,
        "POST",
        "/api/v1/query",
        token,
        Some(Json(serde_json::json!({
            "query": "Raft",
            "filters": {"max_sensitivity": "local-only"}
        }))),
    )
    .await;
    assert_eq!(response.0, StatusCode::CREATED);
    let payload: Value = serde_json::from_slice(&response.1).unwrap();
    assert_eq!(payload["data"]["state"], "answered");
    payload["data"].clone()
}

#[tokio::test]
async fn ordinary_queries_capture_no_feedback_until_the_user_confirms() {
    let system = test_system();
    let token = "local-secret".to_string();
    let _ = write_corpus(&system, "Raft");
    let app = feedback_app(&system, &token, true);
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
    let run = run_governed_query(app.clone(), &token).await;
    let response = request(
        app,
        "GET",
        &format!(
            "/api/v1/query/runs/{}/feedback",
            run["run_id"].as_str().unwrap()
        ),
        &token,
        None,
    )
    .await;
    assert_eq!(response.0, StatusCode::OK);
    let payload: Value = serde_json::from_slice(&response.1).unwrap();
    assert_eq!(payload["data"]["interactions"].as_array().unwrap().len(), 0);
    assert_eq!(payload["data"]["extractions"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn confirmed_feedback_creates_an_immutable_raw_and_a_reviewable_candidate() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (_, _, _) = write_corpus(&system, "Raft");
    let app = feedback_app(&system, &token, true);
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
    let run = run_governed_query(app.clone(), &token).await;
    let run_id = run["run_id"].as_str().unwrap();
    let response = request(
        app.clone(),
        "POST",
        &format!("/api/v1/query/runs/{run_id}/feedback"),
        &token,
        Some(Json(serde_json::json!({
            "feedback_action": "new_claim",
            "feedback_text": "Add the missing claim about governed feedback.",
            "actor": "local-user"
        }))),
    )
    .await;
    assert_eq!(response.0, StatusCode::CREATED);
    let payload: Value = serde_json::from_slice(&response.1).unwrap();
    let confirmation = &payload["data"];
    assert_eq!(confirmation["interaction"]["feedback_action"], "new_claim");
    assert!(confirmation["interaction"]["content_sha256"].is_string());
    assert_eq!(confirmation["extraction"]["state"], "completed");
    assert_eq!(confirmation["extraction"]["attempt_count"], 1);
    assert!(confirmation["extraction"]["input_sha256"].is_string());
    assert!(confirmation["extraction"]["output_sha256"].is_string());
    assert!(
        confirmation["extraction"]["candidate_id"]
            .as_str()
            .unwrap()
            .starts_with("cad_")
    );
    let proposal_id = confirmation["extraction"]["proposal_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(proposal_id.starts_with("proposal_"));
    assert_eq!(
        confirmation["proposal"]["kind"],
        "candidate_assertion_promotion"
    );
    assert_eq!(confirmation["proposal"]["status"], "proposed");

    let duplicate = request(
        app.clone(),
        "POST",
        &format!("/api/v1/query/runs/{run_id}/feedback"),
        &token,
        Some(Json(serde_json::json!({
            "feedback_action": "new_claim",
            "feedback_text": "Add the missing claim about governed feedback."
        }))),
    )
    .await;
    assert_eq!(duplicate.0, StatusCode::UNPROCESSABLE_ENTITY);

    let approved = request(
        app.clone(),
        "POST",
        &format!("/api/v1/proposals/{proposal_id}/approve"),
        &token,
        Some(Json(serde_json::json!({"actor": "reviewer"}))),
    )
    .await;
    assert_eq!(approved.0, StatusCode::OK);
    let approved: Value = serde_json::from_slice(&approved.1).unwrap();
    assert_eq!(approved["data"]["result"], "applied");
}

#[tokio::test]
async fn feedback_citing_outside_the_bundle_fails_without_a_candidate() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (_, _, _) = write_corpus(&system, "Raft");
    let app = feedback_app(&system, &token, false);
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
    let run = run_governed_query(app.clone(), &token).await;
    let response = request(
        app.clone(),
        "POST",
        &format!(
            "/api/v1/query/runs/{}/feedback",
            run["run_id"].as_str().unwrap()
        ),
        &token,
        Some(Json(serde_json::json!({
            "feedback_action": "new_claim",
            "feedback_text": "This model response cites outside the bundle."
        }))),
    )
    .await;
    assert_eq!(response.0, StatusCode::UNPROCESSABLE_ENTITY);
    let stored = request(
        app,
        "GET",
        &format!(
            "/api/v1/query/runs/{}/feedback",
            run["run_id"].as_str().unwrap()
        ),
        &token,
        None,
    )
    .await;
    let stored: Value = serde_json::from_slice(&stored.1).unwrap();
    assert_eq!(stored["data"]["interactions"].as_array().unwrap().len(), 1);
    let extraction = &stored["data"]["extractions"][0];
    assert_eq!(extraction["state"], "failed");
    assert!(extraction["candidate_id"].is_null());
    assert!(extraction["proposal_id"].is_null());
}

#[tokio::test]
async fn scope_feedback_is_audited_without_a_knowledge_candidate() {
    let system = test_system();
    let token = "local-secret".to_string();
    let (_, _, _) = write_corpus(&system, "Raft");
    let app = feedback_app(&system, &token, false);
    request(app.clone(), "POST", "/api/v1/index/rebuild", &token, None).await;
    let run = run_governed_query(app.clone(), &token).await;
    let response = request(
        app.clone(),
        "POST",
        &format!(
            "/api/v1/query/runs/{}/feedback",
            run["run_id"].as_str().unwrap()
        ),
        &token,
        Some(Json(serde_json::json!({
            "feedback_action": "scope_issue",
            "feedback_text": "The answer did not include the operational scope."
        }))),
    )
    .await;
    assert_eq!(response.0, StatusCode::CREATED);
    let payload: Value = serde_json::from_slice(&response.1).unwrap();
    assert_eq!(payload["data"]["extraction"]["state"], "completed");
    assert_eq!(
        payload["data"]["extraction"]["scope_warning"],
        "The feedback identifies a missing source scope."
    );
    assert!(payload["data"]["extraction"]["candidate_id"].is_null());
    assert!(payload["data"]["extraction"]["proposal_id"].is_null());
    assert!(payload["data"]["proposal"].is_null());
}

async fn request(
    app: axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Json<Value>>,
) -> RequestResponse {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("{AUTHORIZATION_PREFIX}{token}"));
    let request = match body {
        Some(Json(value)) => request
            .header("content-type", "application/json")
            .body(value.to_string())
            .unwrap(),
        None => request.body(String::new()).unwrap(),
    };
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, bytes)
}

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::Utc;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    chunks::{ChunkRecord, ChunkSetRecord, CitationReference},
    config::{Config, Sensitivity},
    ids::StableId,
    repo::{ConfigError, other_error},
    runtime::{RawRecord, RuntimeStore, TaskRecord},
};

pub const PROMPT_TEMPLATE_ID: &str = "source-extraction-v3";
pub const PROMPT_SCHEMA_VERSION: &str = "source-extraction-schema-v3";
pub const PROMPT_TEMPLATE: &str = r#"You are the local ingestion extractor for LLMCorpus.
Return only one JSON object. Do not generate Stable IDs. Do not modify existing objects.
The title, summary, key points, structure, and classifications must describe only the supplied chunks.
Every candidate assertion and relationship must cite one of the supplied chunk references and reproduce its chunk_set_id, chunk_id, and content_sha256 exactly.
Use relation_type only from: supports, refines, supersedes, contradicts, depends_on, related_to between Wiki Pages, and duplicate_of, version_of, translation_of, supersedes between Sources.
Required JSON keys: title, source_reference, language, summary, key_points, structure, candidate_assertions, candidate_relationships, candidate_classifications, candidate_area_hints, candidate_topic_hints.
Candidate assertions require text, confidence from 0.0 to 1.0, classification, and citations.
Candidate relationships require from_page_title, to_page_title, relation_type, confidence, and citations.
Candidate area hints require title, aliases, confidence from 0.0 to 1.0, inclusion_criteria, and citations.
Candidate topic hints require title, confidence from 0.0 to 1.0, and citations.
Use these arrays only when the cited chunks support the topical grouping; empty arrays are valid."#;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCompletionRequest {
    pub model: String,
    pub system_prompt: String,
    pub user_prompt: String,
    pub max_output_tokens: u32,
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCompletionResponse {
    pub content: String,
    pub response_text: String,
    pub usage: ModelUsage,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

pub trait IngestionModelClient: Send + Sync {
    fn complete(
        &self,
        request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error>;
}

#[derive(Clone)]
pub struct OpenAiCompatibleModelClient {
    endpoint: String,
}

impl OpenAiCompatibleModelClient {
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
        }
    }
}

impl IngestionModelClient for OpenAiCompatibleModelClient {
    fn complete(
        &self,
        request: &ModelCompletionRequest,
    ) -> Result<ModelCompletionResponse, anyhow::Error> {
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .build()?;
        let mut request_builder = client
            .post(format!(
                "{}/chat/completions",
                self.endpoint.trim_end_matches('/')
            ))
            .json(&json!({
                "model": request.model,
                "messages": [
                    {"role": "system", "content": request.system_prompt},
                    {"role": "user", "content": request.user_prompt}
                ],
                "temperature": 0,
                "max_tokens": request.max_output_tokens,
                "response_format": {"type": "json_object"}
            }));
        if let Some(api_key) = &request.api_key {
            request_builder = request_builder.bearer_auth(api_key);
        }
        let response_text = request_builder.send()?.error_for_status()?.text()?;
        let value: serde_json::Value = serde_json::from_str(&response_text)?;
        let content = value["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("model response is missing message content"))?
            .to_string();
        let usage_value = &value["usage"];
        let usage = ModelUsage {
            prompt_tokens: usage_value["prompt_tokens"].as_u64().unwrap_or(0) as u32,
            completion_tokens: usage_value["completion_tokens"].as_u64().unwrap_or(0) as u32,
            total_tokens: usage_value["total_tokens"].as_u64().unwrap_or(0) as u32,
        };
        Ok(ModelCompletionResponse {
            content,
            response_text,
            usage,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct ExtractionReport {
    pub processed: Vec<ExtractionOutcome>,
    pub skipped: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct ExtractionOutcome {
    pub raw_id: String,
    pub extraction_id: Option<String>,
    pub state: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateAssertion {
    pub candidate_id: String,
    pub text: String,
    pub confidence: f64,
    pub classification: String,
    pub citations: Vec<CitationReference>,
    pub extraction_record_id: String,
    pub lifecycle_status: String,
    #[serde(default)]
    pub promoted_assertion_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateRelationship {
    pub candidate_relationship_id: String,
    pub from_page_id: Option<String>,
    pub to_page_id: Option<String>,
    pub from_page_title: String,
    pub to_page_title: String,
    pub relation_type: String,
    pub confidence: f64,
    pub citations: Vec<CitationReference>,
    pub extraction_record_id: String,
    pub lifecycle_status: String,
    /// The Relationship Record this candidate became after its approval.
    #[serde(default)]
    pub promoted_relationship_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateAreaHint {
    pub candidate_area_id: String,
    pub title: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub confidence: f64,
    #[serde(default)]
    pub inclusion_criteria: String,
    pub citations: Vec<CitationReference>,
    pub extraction_record_id: String,
    pub lifecycle_status: String,
    #[serde(default)]
    pub promoted_area_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CandidateTopicHint {
    pub candidate_topic_id: String,
    pub title: String,
    pub confidence: f64,
    pub citations: Vec<CitationReference>,
    pub extraction_record_id: String,
    pub lifecycle_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SourceRecord {
    pub source_id: String,
    /// The access classification that controls where the Source may be processed.
    #[serde(default)]
    pub sensitivity: Sensitivity,
    pub original_raw_id: String,
    pub readable_raw_id: String,
    pub chunk_set_id: String,
    pub title: String,
    pub lifecycle_status: String,
    pub extraction_status: String,
    pub extraction_record_id: String,
    pub summary: String,
    pub key_points: Vec<String>,
    pub structure: String,
    pub candidate_assertions: Vec<CandidateAssertion>,
    pub candidate_relationships: Vec<CandidateRelationship>,
    pub candidate_classifications: Vec<String>,
    #[serde(default)]
    pub candidate_area_hints: Vec<CandidateAreaHint>,
    #[serde(default)]
    pub candidate_topic_hints: Vec<CandidateTopicHint>,
    #[serde(default)]
    pub primary_area_id: Option<String>,
    #[serde(default)]
    pub topics: Vec<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionRecord {
    pub extraction_id: String,
    pub source_id: Option<String>,
    pub raw_id: String,
    pub chunk_set_id: String,
    pub model: String,
    pub prompt_template_id: String,
    pub prompt_template_sha256: String,
    pub prompt_schema_version: String,
    pub input_chunks: Vec<CitationReference>,
    pub output_sha256: Option<String>,
    pub usage: Option<ModelUsage>,
    pub started_at: String,
    pub completed_at: Option<String>,
    pub attempt_count: u32,
    pub state: String,
    pub error: Option<String>,
    pub prompt_path: String,
    pub response_path: String,
    pub normalized_output_json: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceManifest {
    api_version: u32,
    #[serde(flatten)]
    pub source: SourceRecord,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExtractionManifest {
    api_version: u32,
    #[serde(flatten)]
    record: ExtractionRecord,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ModelExtractionOutput {
    title: String,
    source_reference: String,
    language: String,
    summary: String,
    key_points: Vec<String>,
    structure: String,
    candidate_assertions: Vec<ModelAssertion>,
    candidate_relationships: Vec<ModelRelationship>,
    candidate_classifications: Vec<String>,
    #[serde(default)]
    candidate_area_hints: Vec<ModelAreaHint>,
    #[serde(default)]
    candidate_topic_hints: Vec<ModelTopicHint>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ModelAssertion {
    text: String,
    confidence: f64,
    classification: String,
    citations: Vec<CitationReference>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ModelRelationship {
    from_page_title: String,
    to_page_title: String,
    relation_type: String,
    confidence: f64,
    citations: Vec<CitationReference>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ModelAreaHint {
    title: String,
    #[serde(default)]
    aliases: Vec<String>,
    confidence: f64,
    #[serde(default)]
    inclusion_criteria: String,
    citations: Vec<CitationReference>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ModelTopicHint {
    title: String,
    confidence: f64,
    citations: Vec<CitationReference>,
}

struct SourceBuildContext<'a> {
    raw: &'a RawRecord,
    chunk_set: &'a ChunkSetRecord,
    output: &'a ModelExtractionOutput,
    wiki_pages: &'a WikiPageIndex,
    source_id: &'a str,
    extraction_id: &'a str,
    timestamp: &'a str,
}

pub struct ExtractionService {
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
    client: Arc<dyn IngestionModelClient>,
    run_lock: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Debug, Default)]
struct WikiPageIndex {
    pages_by_title: HashMap<String, String>,
}

impl WikiPageIndex {
    fn load(repository: &Path) -> Result<Self, ConfigError> {
        let mut index = Self::default();
        let wiki_dir = repository.join("wiki");
        if !wiki_dir.exists() {
            return Ok(index);
        }
        for entry in std::fs::read_dir(&wiki_dir).map_err(other_error)? {
            let path = entry.map_err(other_error)?.path();
            if !path.extension().is_some_and(|extension| extension == "md") {
                continue;
            }
            let Some(page_id) = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
            else {
                continue;
            };
            let content = std::fs::read_to_string(&path).map_err(other_error)?;
            let title = wiki_page_title(&content).unwrap_or_else(|| page_id.clone());
            index
                .pages_by_title
                .insert(title.to_ascii_lowercase(), page_id);
        }
        Ok(index)
    }

    fn resolve(&self, title: &str) -> Option<String> {
        self.pages_by_title
            .get(&title.trim().to_ascii_lowercase())
            .cloned()
    }
}

fn wiki_page_title(content: &str) -> Option<String> {
    let content = content.trim();
    let rest = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))?;
    let end = rest.find("\n---")?;
    let frontmatter: serde_yaml::Value = serde_yaml::from_str(&rest[..end]).ok()?;
    frontmatter
        .get("title")
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

impl ExtractionService {
    pub fn new(
        repository: impl Into<PathBuf>,
        config: Config,
        store: RuntimeStore,
        client: Arc<dyn IngestionModelClient>,
    ) -> Self {
        Self {
            repository: repository.into(),
            config,
            store,
            client,
            run_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub async fn run_once(&self) -> Result<ExtractionReport, ConfigError> {
        let _guard = self.run_lock.lock().await;
        self.reconcile_extraction_projections()?;
        let mut report = ExtractionReport {
            processed: Vec::new(),
            skipped: Vec::new(),
        };
        for raw in self.store.list_raws()? {
            if !raw.manifest_committed {
                continue;
            }
            let outcome = self.process_raw(&raw).await?;
            match outcome {
                Some(outcome) => report.processed.push(outcome),
                None => report.skipped.push(raw.raw_id),
            }
        }
        Ok(report)
    }

    pub fn reconcile_extraction_projections(&self) -> Result<(), ConfigError> {
        let source_dir = self.repository.join("sources");
        if !source_dir.exists() {
            return Ok(());
        }
        for entry in std::fs::read_dir(&source_dir).map_err(other_error)? {
            let path = entry.map_err(other_error)?.path();
            if path.extension().is_some_and(|extension| extension == "md") {
                let content = std::fs::read_to_string(&path).map_err(other_error)?;
                let manifest = parse_source_manifest(&content)?;
                self.store.save_source(&manifest.source)?;
            }
        }
        let extraction_dir = self.repository.join("extractions");
        if !extraction_dir.exists() {
            return Ok(());
        }
        for source_dir in std::fs::read_dir(&extraction_dir).map_err(other_error)? {
            let source_dir = source_dir.map_err(other_error)?.path();
            if !source_dir.is_dir() {
                continue;
            }
            for entry in std::fs::read_dir(&source_dir).map_err(other_error)? {
                let path = entry.map_err(other_error)?.path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "yaml")
                {
                    let yaml = std::fs::read_to_string(&path).map_err(other_error)?;
                    let manifest: ExtractionManifest =
                        serde_yaml::from_str(&yaml).map_err(other_error)?;
                    let mut record = manifest.record;
                    record.normalized_output_json = None;
                    self.store.save_extraction_record(&record)?;
                }
            }
        }
        Ok(())
    }

    async fn process_raw(&self, raw: &RawRecord) -> Result<Option<ExtractionOutcome>, ConfigError> {
        let task_key = format!("extraction:{}", raw.raw_id);
        let task = self.store.upsert_task(&task_key, &raw.raw_id)?;
        if task.state == "completed" || task.state == "dead_letter" {
            return Ok(None);
        }
        if self.store.find_source_by_raw(&raw.raw_id)?.is_some() {
            self.store
                .record_task_result(&task_key, &raw.raw_id, "completed", None)?;
            return Ok(None);
        }
        if task.state == "retrying" && !retry_due(&task, &self.config) {
            return Ok(None);
        }

        let Some(chunk_set) = self
            .store
            .chunk_sets_for_raw(&raw.raw_id)?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        let chunks = self.store.chunks_for_set(&chunk_set.chunk_set_id)?;
        if chunks.is_empty() {
            return Ok(None);
        }

        self.store.begin_task_attempt(&task_key, "extracting")?;
        let task = self.store.upsert_task(&task_key, &raw.raw_id)?;
        let started_at = Utc::now().to_rfc3339();
        let sensitivity = self.config.sensitivity.default;
        if !self
            .config
            .sensitivity
            .model_dispatch
            .iter()
            .any(|allowed| allowed == &sensitivity)
        {
            let error = format!(
                "sensitivity boundary rejects dispatch for {sensitivity:?}; configured dispatch levels do not include it"
            );
            let record = self.record_attempt(
                None,
                raw,
                &chunk_set,
                &chunks,
                started_at,
                task.attempt_count,
                "failed",
                Some(&error),
                None,
                None,
                None,
            )?;
            self.store
                .record_task_result(&task_key, &raw.raw_id, "dead_letter", Some(&error))?;
            return Ok(Some(ExtractionOutcome {
                raw_id: raw.raw_id.clone(),
                extraction_id: Some(record.extraction_id),
                state: "dead_letter".to_string(),
                error: Some(error),
            }));
        }

        let input_chunks = chunks
            .iter()
            .map(|chunk| CitationReference {
                chunk_set_id: chunk.chunk_set_id.clone(),
                chunk_id: chunk.chunk_id.clone(),
                content_sha256: chunk.content_sha256.clone(),
            })
            .collect::<Vec<_>>();
        let user_prompt = build_user_prompt(raw, &chunks);
        if contains_forbidden_pattern(&user_prompt, &self.config.sensitivity.intercept_patterns) {
            let error = "sensitivity interception rejected model input for a configured secret or private path pattern".to_string();
            let record = self.record_attempt(
                None,
                raw,
                &chunk_set,
                &chunks,
                started_at,
                task.attempt_count,
                "failed",
                Some(&error),
                None,
                None,
                None,
            )?;
            self.store
                .record_task_result(&task_key, &raw.raw_id, "dead_letter", Some(&error))?;
            return Ok(Some(ExtractionOutcome {
                raw_id: raw.raw_id.clone(),
                extraction_id: Some(record.extraction_id),
                state: "dead_letter".to_string(),
                error: Some(error),
            }));
        }
        let request = ModelCompletionRequest {
            model: self.config.model.ingestion_model.clone(),
            system_prompt: PROMPT_TEMPLATE.to_string(),
            user_prompt: user_prompt.clone(),
            max_output_tokens: self.config.model.max_output_tokens,
            api_key: self
                .config
                .model
                .api_key_env
                .as_ref()
                .and_then(|name| std::env::var(name).ok())
                .filter(|value| !value.trim().is_empty()),
        };
        let client = self.client.clone();
        let dispatch_result = tokio::task::spawn_blocking(move || client.complete(&request)).await;
        let dispatch_result = match dispatch_result {
            Ok(result) => result,
            Err(join_error) => Err(anyhow::anyhow!(join_error.to_string())),
        };

        let response = match dispatch_result {
            Ok(response) => response,
            Err(error) => {
                let error = error.to_string();
                let record = self.record_attempt(
                    None,
                    raw,
                    &chunk_set,
                    &chunks,
                    started_at,
                    task.attempt_count,
                    "failed",
                    Some(&error),
                    None,
                    None,
                    None,
                )?;
                let state = if task.attempt_count >= self.config.tasks.max_attempts {
                    "dead_letter"
                } else {
                    "retrying"
                };
                self.store
                    .record_task_result(&task_key, &raw.raw_id, state, Some(&error))?;
                return Ok(Some(ExtractionOutcome {
                    raw_id: raw.raw_id.clone(),
                    extraction_id: Some(record.extraction_id),
                    state: state.to_string(),
                    error: Some(error),
                }));
            }
        };

        let parse_result = serde_json::from_str::<ModelExtractionOutput>(response.content.trim());
        let output = match parse_result {
            Ok(output) => match validate_output(&output, raw, &chunk_set, &chunks, &self.store) {
                Ok(()) => output,
                Err(error) => {
                    let error = error.to_string();
                    return Ok(Some(self.record_failure(
                        raw,
                        &chunk_set,
                        &chunks,
                        &task_key,
                        &task,
                        started_at,
                        Some(response.usage),
                        Some(response.response_text),
                        error,
                    )?));
                }
            },
            Err(error) => {
                return Ok(Some(self.record_failure(
                    raw,
                    &chunk_set,
                    &chunks,
                    &task_key,
                    &task,
                    started_at,
                    Some(response.usage),
                    Some(response.response_text),
                    error.to_string(),
                )?));
            }
        };

        let extraction_id = StableId::generate("ext_")?;
        let source_id = StableId::generate("src_")?;
        let normalized_output_json = serde_json::to_string(&output).map_err(other_error)?;
        let completed_at = Utc::now().to_rfc3339();
        let wiki_pages = WikiPageIndex::load(&self.repository)?;
        let source_record = self.build_source(&SourceBuildContext {
            raw,
            chunk_set: &chunk_set,
            output: &output,
            wiki_pages: &wiki_pages,
            source_id: source_id.as_str(),
            extraction_id: extraction_id.as_str(),
            timestamp: &completed_at,
        })?;
        let prompt_path = self
            .runtime_model_path("prompts", extraction_id.as_str())
            .await?;
        let response_path = self
            .runtime_model_path("responses", extraction_id.as_str())
            .await?;
        tokio::fs::write(&prompt_path, format!("{PROMPT_TEMPLATE}\n\n{user_prompt}"))
            .await
            .map_err(other_error)?;
        tokio::fs::write(&response_path, &response.response_text)
            .await
            .map_err(other_error)?;
        let record = ExtractionRecord {
            extraction_id: extraction_id.as_str().to_string(),
            source_id: Some(source_record.source_id.clone()),
            raw_id: raw.raw_id.clone(),
            chunk_set_id: chunk_set.chunk_set_id.clone(),
            model: self.config.model.ingestion_model.clone(),
            prompt_template_id: PROMPT_TEMPLATE_ID.to_string(),
            prompt_template_sha256: prompt_template_sha256(),
            prompt_schema_version: PROMPT_SCHEMA_VERSION.to_string(),
            input_chunks,
            output_sha256: Some(hash_text(&normalized_output_json)),
            usage: Some(response.usage),
            started_at,
            completed_at: Some(completed_at.clone()),
            attempt_count: task.attempt_count,
            state: "completed".to_string(),
            error: None,
            prompt_path: prompt_path.to_string_lossy().into_owned(),
            response_path: response_path.to_string_lossy().into_owned(),
            normalized_output_json: Some(normalized_output_json),
        };

        let manifest_path = self
            .repository
            .join("sources")
            .join(format!("{}.md", source_record.source_id));
        let page = render_source_page(&source_record);
        tokio::fs::write(&manifest_path, page)
            .await
            .map_err(other_error)?;
        let extraction_path = self
            .repository
            .join("extractions")
            .join(&source_record.source_id)
            .join(format!("{}.yaml", record.extraction_id));
        if let Some(parent) = extraction_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(other_error)?;
        }
        let extraction_yaml = serde_yaml::to_string(&ExtractionManifest {
            api_version: 1,
            record: self.public_record(&record),
        })
        .map_err(other_error)?;
        tokio::fs::write(&extraction_path, extraction_yaml)
            .await
            .map_err(other_error)?;
        self.store.save_source(&source_record)?;
        self.store.save_extraction_record(&record)?;
        crate::ingestion::commit_authoritative_file(
            &self.repository,
            &extraction_path,
            &self.config,
            &format!("chore(extractions): commit {}", record.extraction_id),
        )?;
        crate::ingestion::commit_authoritative_file(
            &self.repository,
            &manifest_path,
            &self.config,
            &format!("feat(sources): extract {}", source_record.source_id),
        )?;
        self.store
            .record_task_result(&task_key, &raw.raw_id, "completed", None)?;
        Ok(Some(ExtractionOutcome {
            raw_id: raw.raw_id.clone(),
            extraction_id: Some(record.extraction_id),
            state: "completed".to_string(),
            error: None,
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn record_failure(
        &self,
        raw: &RawRecord,
        chunk_set: &ChunkSetRecord,
        chunks: &[ChunkRecord],
        task_key: &str,
        task: &TaskRecord,
        started_at: String,
        usage: Option<ModelUsage>,
        response_text: Option<String>,
        error: String,
    ) -> Result<ExtractionOutcome, ConfigError> {
        let record = self.record_attempt(
            None,
            raw,
            chunk_set,
            chunks,
            started_at,
            task.attempt_count,
            "failed",
            Some(&error),
            usage,
            response_text,
            None,
        )?;
        let state = if task.attempt_count >= self.config.tasks.max_attempts {
            "dead_letter"
        } else {
            "retrying"
        };
        self.store
            .record_task_result(task_key, &raw.raw_id, state, Some(&error))?;
        Ok(ExtractionOutcome {
            raw_id: raw.raw_id.clone(),
            extraction_id: Some(record.extraction_id),
            state: state.to_string(),
            error: Some(error),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn record_attempt(
        &self,
        source_id: Option<&str>,
        raw: &RawRecord,
        chunk_set: &ChunkSetRecord,
        chunks: &[ChunkRecord],
        started_at: String,
        attempt_count: u32,
        state: &str,
        error: Option<&str>,
        usage: Option<ModelUsage>,
        response_text: Option<String>,
        normalized_output: Option<String>,
    ) -> Result<ExtractionRecord, ConfigError> {
        let extraction_id = StableId::generate("ext_")?;
        let input_chunks = chunks
            .iter()
            .map(|chunk| CitationReference {
                chunk_set_id: chunk.chunk_set_id.clone(),
                chunk_id: chunk.chunk_id.clone(),
                content_sha256: chunk.content_sha256.clone(),
            })
            .collect::<Vec<_>>();
        let prompt = format!("{PROMPT_TEMPLATE}\n\n{}", build_user_prompt(raw, chunks));
        let response = response_text.unwrap_or_default();
        let prompt_path = self
            .config
            .runtime
            .home
            .join("extractions")
            .join("prompts")
            .join(format!("{}.txt", extraction_id));
        let response_path = self
            .config
            .runtime
            .home
            .join("extractions")
            .join("responses")
            .join(format!("{}.txt", extraction_id));
        if let Some(parent) = prompt_path.parent() {
            std::fs::create_dir_all(parent).map_err(other_error)?;
        }
        if let Some(parent) = response_path.parent() {
            std::fs::create_dir_all(parent).map_err(other_error)?;
        }
        std::fs::write(&prompt_path, prompt).map_err(other_error)?;
        std::fs::write(&response_path, response).map_err(other_error)?;
        let completed_at = Utc::now().to_rfc3339();
        let record = ExtractionRecord {
            extraction_id: extraction_id.as_str().to_string(),
            source_id: source_id.map(str::to_string),
            raw_id: raw.raw_id.clone(),
            chunk_set_id: chunk_set.chunk_set_id.clone(),
            model: self.config.model.ingestion_model.clone(),
            prompt_template_id: PROMPT_TEMPLATE_ID.to_string(),
            prompt_template_sha256: prompt_template_sha256(),
            prompt_schema_version: PROMPT_SCHEMA_VERSION.to_string(),
            input_chunks,
            output_sha256: normalized_output.as_deref().map(hash_text),
            usage,
            started_at,
            completed_at: Some(completed_at),
            attempt_count,
            state: state.to_string(),
            error: error.map(str::to_string),
            prompt_path: prompt_path.to_string_lossy().into_owned(),
            response_path: response_path.to_string_lossy().into_owned(),
            normalized_output_json: normalized_output,
        };
        self.store.save_extraction_record(&record)?;
        Ok(record)
    }

    async fn runtime_model_path(
        &self,
        kind: &str,
        extraction_id: &str,
    ) -> Result<PathBuf, ConfigError> {
        let path = self
            .config
            .runtime
            .home
            .join("extractions")
            .join(kind)
            .join(format!("{extraction_id}.txt"));
        if let Some(parent) = path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(other_error)?;
        }
        Ok(path)
    }

    fn build_source(&self, context: &SourceBuildContext<'_>) -> Result<SourceRecord, ConfigError> {
        let assertions = context
            .output
            .candidate_assertions
            .iter()
            .map(|candidate| {
                Ok(CandidateAssertion {
                    candidate_id: StableId::generate("cad_")?.as_str().to_string(),
                    text: candidate.text.trim().to_string(),
                    confidence: candidate.confidence,
                    classification: candidate.classification.trim().to_string(),
                    citations: candidate.citations.clone(),
                    extraction_record_id: context.extraction_id.to_string(),
                    lifecycle_status: "new".to_string(),
                    promoted_assertion_id: None,
                })
            })
            .collect::<Result<Vec<_>, ConfigError>>()?;
        let relationships = context
            .output
            .candidate_relationships
            .iter()
            .map(|candidate| {
                Ok(CandidateRelationship {
                    candidate_relationship_id: StableId::generate("crel_")?.as_str().to_string(),
                    from_page_id: context.wiki_pages.resolve(&candidate.from_page_title),
                    to_page_id: context.wiki_pages.resolve(&candidate.to_page_title),
                    from_page_title: candidate.from_page_title.trim().to_string(),
                    to_page_title: candidate.to_page_title.trim().to_string(),
                    relation_type: candidate.relation_type.trim().to_string(),
                    confidence: candidate.confidence,
                    citations: candidate.citations.clone(),
                    extraction_record_id: context.extraction_id.to_string(),
                    lifecycle_status: "new".to_string(),
                    promoted_relationship_id: None,
                })
            })
            .collect::<Result<Vec<_>, ConfigError>>()?;
        let area_hints = context
            .output
            .candidate_area_hints
            .iter()
            .map(|hint| {
                Ok(CandidateAreaHint {
                    candidate_area_id: StableId::generate("carea_")?.as_str().to_string(),
                    title: hint.title.trim().to_string(),
                    aliases: hint
                        .aliases
                        .iter()
                        .map(|alias| alias.trim().to_string())
                        .filter(|alias| !alias.is_empty())
                        .collect(),
                    confidence: hint.confidence,
                    inclusion_criteria: hint.inclusion_criteria.trim().to_string(),
                    citations: hint.citations.clone(),
                    extraction_record_id: context.extraction_id.to_string(),
                    lifecycle_status: "new".to_string(),
                    promoted_area_id: None,
                })
            })
            .collect::<Result<Vec<_>, ConfigError>>()?;
        let topic_hints = context
            .output
            .candidate_topic_hints
            .iter()
            .map(|hint| {
                Ok(CandidateTopicHint {
                    candidate_topic_id: StableId::generate("ctopic_")?.as_str().to_string(),
                    title: hint.title.trim().to_string(),
                    confidence: hint.confidence,
                    citations: hint.citations.clone(),
                    extraction_record_id: context.extraction_id.to_string(),
                    lifecycle_status: "new".to_string(),
                })
            })
            .collect::<Result<Vec<_>, ConfigError>>()?;
        Ok(SourceRecord {
            source_id: context.source_id.to_string(),
            sensitivity: self.config.sensitivity.default,
            original_raw_id: context.raw.raw_id.clone(),
            readable_raw_id: context.raw.raw_id.clone(),
            chunk_set_id: context.chunk_set.chunk_set_id.clone(),
            title: context.output.title.trim().to_string(),
            lifecycle_status: "active".to_string(),
            extraction_status: "completed".to_string(),
            extraction_record_id: context.extraction_id.to_string(),
            summary: context.output.summary.trim().to_string(),
            key_points: context.output.key_points.clone(),
            structure: context.output.structure.trim().to_string(),
            candidate_assertions: assertions,
            candidate_relationships: relationships,
            candidate_classifications: context.output.candidate_classifications.clone(),
            candidate_area_hints: area_hints,
            candidate_topic_hints: topic_hints,
            primary_area_id: None,
            topics: Vec::new(),
            created_at: context.timestamp.to_string(),
            updated_at: context.timestamp.to_string(),
        })
    }

    fn public_record(&self, record: &ExtractionRecord) -> ExtractionRecord {
        let mut record = record.clone();
        record.normalized_output_json = None;
        record
    }
}

impl RuntimeStore {
    pub fn save_source(&self, source: &SourceRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO sources (source_id, original_raw_id, readable_raw_id, chunk_set_id, title, lifecycle_status, extraction_status, extraction_record_id, summary, key_points_json, structure, candidate_assertions_json, candidate_relationships_json, candidate_classifications_json, candidate_area_hints_json, candidate_topic_hints_json, primary_area_id, topics_json, created_at, updated_at, sensitivity)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
                 ON CONFLICT(source_id) DO UPDATE SET
                   title = excluded.title,
                   lifecycle_status = excluded.lifecycle_status,
                   extraction_status = excluded.extraction_status,
                   extraction_record_id = excluded.extraction_record_id,
                   summary = excluded.summary,
                   key_points_json = excluded.key_points_json,
                   structure = excluded.structure,
                   candidate_assertions_json = excluded.candidate_assertions_json,
                   candidate_relationships_json = excluded.candidate_relationships_json,
                   candidate_classifications_json = excluded.candidate_classifications_json,
                   candidate_area_hints_json = excluded.candidate_area_hints_json,
                   candidate_topic_hints_json = excluded.candidate_topic_hints_json,
                   primary_area_id = excluded.primary_area_id,
                   topics_json = excluded.topics_json,
                   updated_at = excluded.updated_at,
                   sensitivity = excluded.sensitivity",
                rusqlite::params![
                    source.source_id,
                    source.original_raw_id,
                    source.readable_raw_id,
                    source.chunk_set_id,
                    source.title,
                    source.lifecycle_status,
                    source.extraction_status,
                    source.extraction_record_id,
                    source.summary,
                    serde_json::to_string(&source.key_points).map_err(other_error)?,
                    source.structure,
                    serde_json::to_string(&source.candidate_assertions).map_err(other_error)?,
                    serde_json::to_string(&source.candidate_relationships).map_err(other_error)?,
                    serde_json::to_string(&source.candidate_classifications).map_err(other_error)?,
                    serde_json::to_string(&source.candidate_area_hints).map_err(other_error)?,
                    serde_json::to_string(&source.candidate_topic_hints).map_err(other_error)?,
                    source.primary_area_id,
                    serde_json::to_string(&source.topics).map_err(other_error)?,
                    source.created_at,
                    source.updated_at,
                    source.sensitivity.as_str()
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn list_sources(&self) -> Result<Vec<SourceRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT source_id, original_raw_id, readable_raw_id, chunk_set_id, title, lifecycle_status, extraction_status, extraction_record_id, summary, key_points_json, structure, candidate_assertions_json, candidate_relationships_json, candidate_classifications_json, candidate_area_hints_json, candidate_topic_hints_json, primary_area_id, topics_json, created_at, updated_at, sensitivity FROM sources ORDER BY created_at, source_id")
            .map_err(other_error)?;
        statement
            .query_map([], map_source)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn find_source_by_raw(&self, raw_id: &str) -> Result<Option<SourceRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT source_id, original_raw_id, readable_raw_id, chunk_set_id, title, lifecycle_status, extraction_status, extraction_record_id, summary, key_points_json, structure, candidate_assertions_json, candidate_relationships_json, candidate_classifications_json, candidate_area_hints_json, candidate_topic_hints_json, primary_area_id, topics_json, created_at, updated_at, sensitivity FROM sources WHERE original_raw_id = ?1",
                [raw_id],
                map_source,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn get_source(&self, source_id: &str) -> Result<Option<SourceRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT source_id, original_raw_id, readable_raw_id, chunk_set_id, title, lifecycle_status, extraction_status, extraction_record_id, summary, key_points_json, structure, candidate_assertions_json, candidate_relationships_json, candidate_classifications_json, candidate_area_hints_json, candidate_topic_hints_json, primary_area_id, topics_json, created_at, updated_at, sensitivity FROM sources WHERE source_id = ?1",
                [source_id],
                map_source,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn save_extraction_record(&self, record: &ExtractionRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO extraction_records (extraction_id, source_id, raw_id, chunk_set_id, model, prompt_template_id, prompt_template_sha256, prompt_schema_version, input_chunks_json, output_sha256, prompt_tokens, completion_tokens, total_tokens, started_at, completed_at, attempt_count, state, error, prompt_path, response_path, normalized_output_json)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)
                 ON CONFLICT(extraction_id) DO UPDATE SET
                   source_id = excluded.source_id,
                   completed_at = excluded.completed_at,
                   attempt_count = excluded.attempt_count,
                   state = excluded.state,
                   error = excluded.error,
                   output_sha256 = excluded.output_sha256,
                   normalized_output_json = excluded.normalized_output_json",
                rusqlite::params![
                    record.extraction_id,
                    record.source_id,
                    record.raw_id,
                    record.chunk_set_id,
                    record.model,
                    record.prompt_template_id,
                    record.prompt_template_sha256,
                    record.prompt_schema_version,
                    serde_json::to_string(&record.input_chunks).map_err(other_error)?,
                    record.output_sha256,
                    record.usage.map(|usage| usage.prompt_tokens),
                    record.usage.map(|usage| usage.completion_tokens),
                    record.usage.map(|usage| usage.total_tokens),
                    record.started_at,
                    record.completed_at,
                    record.attempt_count,
                    record.state,
                    record.error,
                    record.prompt_path,
                    record.response_path,
                    record.normalized_output_json
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn list_extraction_records(&self) -> Result<Vec<ExtractionRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT extraction_id, source_id, raw_id, chunk_set_id, model, prompt_template_id, prompt_template_sha256, prompt_schema_version, input_chunks_json, output_sha256, prompt_tokens, completion_tokens, total_tokens, started_at, completed_at, attempt_count, state, error, prompt_path, response_path, normalized_output_json FROM extraction_records ORDER BY started_at, extraction_id")
            .map_err(other_error)?;
        statement
            .query_map([], map_extraction_record)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn get_extraction_record(
        &self,
        extraction_id: &str,
    ) -> Result<Option<ExtractionRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT extraction_id, source_id, raw_id, chunk_set_id, model, prompt_template_id, prompt_template_sha256, prompt_schema_version, input_chunks_json, output_sha256, prompt_tokens, completion_tokens, total_tokens, started_at, completed_at, attempt_count, state, error, prompt_path, response_path, normalized_output_json FROM extraction_records WHERE extraction_id = ?1",
                [extraction_id],
                map_extraction_record,
            )
            .optional()
            .map_err(other_error)
    }
}

fn map_source(row: &rusqlite::Row<'_>) -> rusqlite::Result<SourceRecord> {
    let key_points: String = row.get(9)?;
    let assertions: String = row.get(11)?;
    let relationships: String = row.get(12)?;
    let classifications: String = row.get(13)?;
    let area_hints: String = row.get(14)?;
    let topic_hints: String = row.get(15)?;
    Ok(SourceRecord {
        source_id: row.get(0)?,
        sensitivity: Sensitivity::parse(&row.get::<_, String>(20)?)
            .unwrap_or(Sensitivity::LocalOnly),
        original_raw_id: row.get(1)?,
        readable_raw_id: row.get(2)?,
        chunk_set_id: row.get(3)?,
        title: row.get(4)?,
        lifecycle_status: row.get(5)?,
        extraction_status: row.get(6)?,
        extraction_record_id: row.get(7)?,
        summary: row.get(8)?,
        key_points: serde_json::from_str(&key_points).map_err(json_conversion_error(9))?,
        structure: row.get(10)?,
        candidate_assertions: serde_json::from_str(&assertions)
            .map_err(json_conversion_error(11))?,
        candidate_relationships: serde_json::from_str(&relationships)
            .map_err(json_conversion_error(12))?,
        candidate_classifications: serde_json::from_str(&classifications)
            .map_err(json_conversion_error(13))?,
        candidate_area_hints: serde_json::from_str(&area_hints)
            .map_err(json_conversion_error(14))?,
        candidate_topic_hints: serde_json::from_str(&topic_hints)
            .map_err(json_conversion_error(15))?,
        primary_area_id: row.get(16).ok().flatten(),
        topics: row
            .get::<_, String>(17)
            .map(|topics| serde_json::from_str(&topics).unwrap_or_default())
            .unwrap_or_default(),
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

fn map_extraction_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<ExtractionRecord> {
    let input_chunks: String = row.get(8)?;
    let usage_prompt: Option<i64> = row.get(10)?;
    let usage_completion: Option<i64> = row.get(11)?;
    let usage_total: Option<i64> = row.get(12)?;
    Ok(ExtractionRecord {
        extraction_id: row.get(0)?,
        source_id: row.get(1)?,
        raw_id: row.get(2)?,
        chunk_set_id: row.get(3)?,
        model: row.get(4)?,
        prompt_template_id: row.get(5)?,
        prompt_template_sha256: row.get(6)?,
        prompt_schema_version: row.get(7)?,
        input_chunks: serde_json::from_str(&input_chunks).map_err(json_conversion_error(8))?,
        output_sha256: row.get(9)?,
        usage: usage_prompt.zip(usage_completion).zip(usage_total).map(
            |((prompt, completion), total)| ModelUsage {
                prompt_tokens: prompt as u32,
                completion_tokens: completion as u32,
                total_tokens: total as u32,
            },
        ),
        started_at: row.get(13)?,
        completed_at: row.get(14)?,
        attempt_count: row.get::<_, i64>(15)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                15,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        state: row.get(16)?,
        error: row.get(17)?,
        prompt_path: row.get(18)?,
        response_path: row.get(19)?,
        normalized_output_json: row.get(20)?,
    })
}

fn json_conversion_error(column: usize) -> impl Fn(serde_json::Error) -> rusqlite::Error + Copy {
    move |error| {
        rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    }
}

fn lock_error() -> ConfigError {
    ConfigError::Invalid("runtime index lock is unavailable".into())
}

fn validate_output(
    output: &ModelExtractionOutput,
    raw: &RawRecord,
    chunk_set: &ChunkSetRecord,
    chunks: &[ChunkRecord],
    store: &RuntimeStore,
) -> Result<(), anyhow::Error> {
    if output.title.trim().is_empty()
        || output.summary.trim().is_empty()
        || output.structure.trim().is_empty()
        || output.language.trim().is_empty()
        || output.key_points.is_empty()
        || output
            .key_points
            .iter()
            .any(|point| point.trim().is_empty())
        || output
            .candidate_classifications
            .iter()
            .any(|classification| classification.trim().is_empty())
    {
        anyhow::bail!("model output contains empty required values");
    }
    if output.source_reference != raw.original_filename {
        anyhow::bail!("model source_reference does not match the dispatched Original Raw");
    }
    let detected_language = if detect_cjk_ratio(chunks) > 0.25 {
        "zh"
    } else {
        "en"
    };
    if output
        .language
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        != detected_language
    {
        anyhow::bail!(
            "model language does not match deterministic chunk language: expected {detected_language}"
        );
    }
    let chunk_ids = chunks
        .iter()
        .map(|chunk| chunk.chunk_id.clone())
        .collect::<HashSet<_>>();
    for assertion in &output.candidate_assertions {
        if assertion.text.trim().is_empty()
            || assertion.classification.trim().is_empty()
            || !(0.0..=1.0).contains(&assertion.confidence)
            || assertion.citations.is_empty()
        {
            anyhow::bail!("candidate assertion has invalid content, confidence, or citations");
        }
        let citation_text = assertion
            .citations
            .iter()
            .filter_map(|citation| {
                chunks
                    .iter()
                    .find(|chunk| chunk.chunk_id == citation.chunk_id)
                    .map(|chunk| chunk.text.to_ascii_lowercase())
            })
            .collect::<Vec<_>>()
            .join("\n");
        let supported = assertion
            .text
            .split(|char: char| !char.is_ascii_alphanumeric())
            .filter(|token| token.len() >= 4)
            .any(|token| citation_text.contains(&token.to_ascii_lowercase()));
        if !supported {
            anyhow::bail!("candidate assertion is not supported by a cited chunk span");
        }
        validate_citation_set(&assertion.citations, chunk_set, &chunk_ids, store)?;
    }
    for relationship in &output.candidate_relationships {
        if relationship.from_page_title.trim().is_empty()
            || relationship.to_page_title.trim().is_empty()
            || !crate::relationships::PROPOSABLE_RELATION_TYPES
                .contains(&relationship.relation_type.as_str())
            || !(0.0..=1.0).contains(&relationship.confidence)
            || relationship.citations.is_empty()
        {
            anyhow::bail!("candidate relationship is unsupported or has invalid citations");
        }
        validate_citation_set(&relationship.citations, chunk_set, &chunk_ids, store)?;
    }
    for hint in &output.candidate_area_hints {
        if hint.title.trim().is_empty()
            || !(0.0..=1.0).contains(&hint.confidence)
            || hint.citations.is_empty()
            || hint.aliases.iter().any(|alias| alias.trim().is_empty())
        {
            anyhow::bail!("candidate area hint has invalid title, confidence, or citations");
        }
        validate_citation_set(&hint.citations, chunk_set, &chunk_ids, store)?;
    }
    for hint in &output.candidate_topic_hints {
        if hint.title.trim().is_empty()
            || !(0.0..=1.0).contains(&hint.confidence)
            || hint.citations.is_empty()
        {
            anyhow::bail!("candidate topic hint has invalid title, confidence, or citations");
        }
        validate_citation_set(&hint.citations, chunk_set, &chunk_ids, store)?;
    }
    Ok(())
}

fn validate_citation_set(
    citations: &[CitationReference],
    chunk_set: &ChunkSetRecord,
    chunk_ids: &HashSet<String>,
    store: &RuntimeStore,
) -> Result<(), anyhow::Error> {
    for reference in citations {
        if reference.chunk_set_id != chunk_set.chunk_set_id
            || !chunk_ids.contains(&reference.chunk_id)
        {
            anyhow::bail!("model cited a chunk outside the dispatched context");
        }
    }
    store
        .validate_citations(citations)
        .map_err(|error| anyhow::anyhow!(error.to_string()))
}

fn detect_cjk_ratio(chunks: &[ChunkRecord]) -> f64 {
    let mut alphabetic = 0_usize;
    let mut cjk = 0_usize;
    for char in chunks.iter().flat_map(|chunk| chunk.text.chars()) {
        if char.is_alphabetic() {
            alphabetic += 1;
        }
        if ('一'..='龥').contains(&char) {
            cjk += 1;
        }
    }
    if alphabetic == 0 {
        return 0.0;
    }
    cjk as f64 / alphabetic as f64
}

fn build_user_prompt(raw: &RawRecord, chunks: &[ChunkRecord]) -> String {
    let mut prompt = format!(
        "SOURCE_REFERENCE: {}\nLANGUAGE: preserve the chunk language\n\nCHUNKS:\n",
        raw.original_filename
    );
    for chunk in chunks {
        prompt.push_str(&format!(
            "<chunk chunk_set_id=\"{}\" chunk_id=\"{}\" content_sha256=\"{}\" heading=\"{}\">\n{}\n</chunk>\n",
            chunk.chunk_set_id,
            chunk.chunk_id,
            chunk.content_sha256,
            chunk.heading_path.join(" > "),
            chunk.text
        ));
    }
    prompt
}

pub fn render_source_page(source: &SourceRecord) -> String {
    let mut page = format!(
        "---\n{}\n---\n\n# {}\n\n## Summary\n{}\n\n## Key Points\n",
        serde_yaml::to_string(&SourceManifest {
            api_version: 1,
            source: source.clone()
        })
        .map_err(|error| other_error(error.to_string()))
        .unwrap_or_default()
        .trim_end(),
        source.title,
        source.summary
    );
    if source.key_points.is_empty() {
        page.push_str("_None_\n");
    } else {
        for point in &source.key_points {
            page.push_str(&format!("- {point}\n"));
        }
    }
    page.push_str(&format!("\n## Structure\n{}\n\n", source.structure));
    page.push_str("## Candidate Assertions\n");
    if source.candidate_assertions.is_empty() {
        page.push_str("_None_\n");
    } else {
        for candidate in &source.candidate_assertions {
            let citations = candidate
                .citations
                .iter()
                .map(|reference| format!("`{}`", reference.chunk_id))
                .collect::<Vec<_>>()
                .join(", ");
            page.push_str(&format!(
                "### {}\n- confidence: {:.2}\n- classification: {}\n- lifecycle: {}\n- evidence: {}\n- {}\n",
                candidate.candidate_id,
                candidate.confidence,
                candidate.classification,
                candidate.lifecycle_status,
                citations,
                candidate.text
            ));
        }
    }
    page.push_str("\n## Candidate Relationships\n");
    if source.candidate_relationships.is_empty() {
        page.push_str("_None_\n");
    } else {
        for candidate in &source.candidate_relationships {
            page.push_str(&render_candidate_relationship(candidate));
        }
    }
    if !source.candidate_area_hints.is_empty() || !source.candidate_topic_hints.is_empty() {
        page.push_str("\n## Candidate Areas\n");
        if source.candidate_area_hints.is_empty() {
            page.push_str("_None_\n");
        } else {
            for hint in &source.candidate_area_hints {
                let citations = hint
                    .citations
                    .iter()
                    .map(|reference| format!("`{}`", reference.chunk_id))
                    .collect::<Vec<_>>()
                    .join(", ");
                page.push_str(&format!(
                    "### {}\n- title: {}\n- aliases: {}\n- confidence: {:.2}\n- inclusion criteria: {}\n- lifecycle: {}\n- evidence: {}\n",
                    hint.candidate_area_id,
                    hint.title,
                    hint.aliases.join("; "),
                    hint.confidence,
                    hint.inclusion_criteria,
                    hint.lifecycle_status,
                    citations,
                ));
            }
        }
        page.push_str("\n## Candidate Topics\n");
        if source.candidate_topic_hints.is_empty() {
            page.push_str("_None_\n");
        } else {
            for hint in &source.candidate_topic_hints {
                let citations = hint
                    .citations
                    .iter()
                    .map(|reference| format!("`{}`", reference.chunk_id))
                    .collect::<Vec<_>>()
                    .join(", ");
                page.push_str(&format!(
                    "- `{}`: {} (confidence {:.2}, lifecycle {}, evidence {})\n",
                    hint.candidate_topic_id,
                    hint.title,
                    hint.confidence,
                    hint.lifecycle_status,
                    citations,
                ));
            }
        }
    }
    page.push_str("\n## Related Wiki Pages\n");
    let related_pages = source
        .candidate_relationships
        .iter()
        .filter_map(|candidate| {
            candidate
                .to_page_id
                .as_ref()
                .map(|page_id| format!("- `{page_id}` ({})\n", candidate.to_page_title))
        })
        .collect::<Vec<_>>();
    if related_pages.is_empty() {
        page.push_str("_None_\n");
    } else {
        for entry in related_pages {
            page.push_str(&entry);
        }
    }
    page
}

fn render_page_endpoint(page_id: Option<&str>, title: &str) -> String {
    match page_id {
        Some(page_id) => format!("`{page_id}` ({title})"),
        None => format!("{title} (unresolved)"),
    }
}

fn render_candidate_relationship(candidate: &CandidateRelationship) -> String {
    let mut line = format!(
        "- `{}`: {} → {} ({}, confidence {:.2}, lifecycle {}",
        candidate.candidate_relationship_id,
        render_page_endpoint(
            candidate.from_page_id.as_deref(),
            &candidate.from_page_title
        ),
        render_page_endpoint(candidate.to_page_id.as_deref(), &candidate.to_page_title),
        candidate.relation_type,
        candidate.confidence,
        candidate.lifecycle_status
    );
    if let Some(relationship_id) = &candidate.promoted_relationship_id {
        line.push_str(&format!(", relationship `{relationship_id}`"));
    }
    line.push_str(")\n");
    line
}

pub fn parse_source_manifest(content: &str) -> Result<SourceManifest, ConfigError> {
    let content = content.trim();
    let rest = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))
        .ok_or_else(|| other_error("Source Page has no YAML frontmatter"))?;
    let end = rest
        .find("\n---")
        .ok_or_else(|| other_error("Source Page frontmatter is unterminated"))?;
    serde_yaml::from_str(&rest[..end]).map_err(other_error)
}

pub(crate) fn hash_text(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("{:x}", hasher.finalize())
}

pub(crate) fn prompt_template_sha256() -> String {
    hash_text(PROMPT_TEMPLATE)
}

fn retry_due(task: &TaskRecord, config: &Config) -> bool {
    crate::ingestion::retry_due(task, config)
}

fn contains_forbidden_pattern(prompt: &str, patterns: &[String]) -> bool {
    let prompt = prompt.to_ascii_lowercase();
    patterns
        .iter()
        .any(|pattern| prompt.contains(pattern.trim().to_ascii_lowercase().as_str()))
}

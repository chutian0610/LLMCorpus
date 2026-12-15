use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    config::Config,
    extraction::parse_source_manifest,
    git,
    ids::StableId,
    markdown::{split_frontmatter, split_sections},
    proposals::{HumanEditRequest, ProposalError, ProposalService},
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
    wiki::{AssertionBlock, WikiPageFrontmatter, parse_wiki_page},
};

/// The directories whose Markdown files are watched for direct human edits.
pub const WATCHED_DIRECTORIES: [&str; 4] = ["wiki", "sources", "areas", "disputes"];

/// The lifecycle vocabulary shared by durable objects.
pub const OBJECT_STATUSES: [&str; 6] = [
    "candidate",
    "draft",
    "active",
    "disputed",
    "deprecated",
    "retired",
];

/// The lifecycle vocabulary of an Assertion.
pub const ASSERTION_STATUSES: [&str; 5] = [
    "candidate",
    "hypothesis",
    "active",
    "disputed",
    "deprecated",
];

pub const QUARANTINE_ID_PREFIX: &str = "quarantine_";
pub const QUARANTINE_DIRECTORY: &str = "quarantine";

const WIKI_REQUIRED_SECTIONS: [&str; 5] = [
    "## Summary",
    "## Assertions",
    "## Relationships",
    "## Disputes",
    "## Sources",
];

const SOURCE_REQUIRED_SECTIONS: [&str; 6] = [
    "## Summary",
    "## Key Points",
    "## Structure",
    "## Candidate Assertions",
    "## Candidate Relationships",
    "## Related Wiki Pages",
];

/// One rule violation found in a direct edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationProblem {
    pub rule: String,
    pub message: String,
}

impl ValidationProblem {
    pub fn new(rule: &str, message: impl Into<String>) -> Self {
        Self {
            rule: rule.to_string(),
            message: message.into(),
        }
    }
}

/// The validation output of one direct edit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditValidation {
    pub errors: Vec<ValidationProblem>,
    pub warnings: Vec<ValidationProblem>,
}

impl EditValidation {
    pub fn is_valid(&self) -> bool {
        self.errors.is_empty()
    }

    fn error(&mut self, rule: &str, message: impl Into<String>) {
        self.errors.push(ValidationProblem::new(rule, message));
    }

    fn warning(&mut self, rule: &str, message: impl Into<String>) {
        self.warnings.push(ValidationProblem::new(rule, message));
    }
}

/// One observed difference between the Git HEAD state and the working tree.
#[derive(Debug, Clone)]
pub struct EditObservation {
    /// The repository-relative path of the edited file.
    pub file_path: String,
    pub object_id: String,
    pub object_type: String,
    /// The authoritative content at Git HEAD, or `None` when the file is new.
    pub before: Option<String>,
    /// The provisional content in the working tree.
    pub after: String,
}

impl EditObservation {
    /// The hash of the provisional working-tree content.
    pub fn content_hash(&self) -> String {
        sha256_hex(self.after.as_bytes())
    }
}

/// The state that one observed edit ended up in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditState {
    /// The edit became a Human Edit Proposal.
    Proposal,
    /// The edit was invalid and entered Quarantine.
    Quarantined,
    /// The edit was already captured by an open proposal.
    Unchanged,
}

/// The outcome of capturing one observed edit.
#[derive(Debug, Clone, Serialize)]
pub struct EditOutcome {
    pub file_path: String,
    pub object_id: String,
    pub object_type: String,
    pub state: EditState,
    pub proposal_id: Option<String>,
    pub quarantine_id: Option<String>,
    pub errors: Vec<ValidationProblem>,
}

/// The report of one edit scan.
#[derive(Debug, Clone, Serialize, Default)]
pub struct EditScanReport {
    pub observed: usize,
    pub proposals: Vec<EditOutcome>,
    pub quarantined: Vec<EditOutcome>,
    pub unchanged: Vec<EditOutcome>,
}

/// One quarantined direct edit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuarantineRecord {
    pub quarantine_id: String,
    pub file_path: String,
    pub object_id: String,
    pub object_type: String,
    pub created_at: String,
    pub errors: Vec<ValidationProblem>,
    pub content_sha256: String,
    pub restored_from_commit: Option<String>,
    pub guidance: String,
    pub content_file: String,
}

#[derive(Debug, Error)]
pub enum EditError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Proposal(#[from] ProposalError),
}

/// Observes direct Markdown edits and routes them through the proposal path.
pub struct HumanEditService {
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
    proposals: ProposalService,
    capture_lock: std::sync::Mutex<()>,
}

impl HumanEditService {
    pub fn new(repository: impl Into<PathBuf>, config: Config, store: RuntimeStore) -> Self {
        let repository = repository.into();
        let proposals = ProposalService::new(repository.clone(), config.clone(), store.clone());
        Self {
            repository,
            config,
            store,
            proposals,
            capture_lock: std::sync::Mutex::new(()),
        }
    }

    /// Lists every working-tree file that differs from Git HEAD.
    pub fn observe(&self) -> Result<Vec<EditObservation>, ConfigError> {
        let head = git::head_commit(&self.repository)?;
        let mut observations = Vec::new();
        for directory in WATCHED_DIRECTORIES {
            let root = self.repository.join(directory);
            let mut paths = Vec::new();
            collect_markdown_files(&root, &mut paths);
            paths.sort();
            for path in paths {
                let Ok(after) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let file_path = relative_path(&self.repository, &path);
                let before = match &head {
                    Some(commit) => git::file_at_commit(&self.repository, commit, &file_path)?,
                    None => None,
                };
                if before.as_deref() == Some(after.as_str()) {
                    continue;
                }
                let object_type = object_type_of(&file_path);
                let object_id = object_id_of(&path, &after, &object_type);
                observations.push(EditObservation {
                    file_path,
                    object_id,
                    object_type,
                    before,
                    after,
                });
            }
        }
        Ok(observations)
    }

    /// Validates every observed edit and captures it as a proposal or a quarantine.
    pub fn capture(&self, reason: Option<&str>) -> Result<EditScanReport, EditError> {
        let observations = self.observe()?;
        self.capture_observations(observations, reason)
    }

    /// Validates the given observations and captures them as proposals or quarantines.
    pub fn capture_observations(
        &self,
        observations: Vec<EditObservation>,
        reason: Option<&str>,
    ) -> Result<EditScanReport, EditError> {
        let _guard = self
            .capture_lock
            .lock()
            .map_err(|error| ConfigError::Other(anyhow::anyhow!(error.to_string())))?;
        let mut report = EditScanReport {
            observed: observations.len(),
            ..EditScanReport::default()
        };
        for observation in observations {
            let outcome = self.capture_one(&observation, reason)?;
            match outcome.state {
                EditState::Proposal => report.proposals.push(outcome),
                EditState::Quarantined => report.quarantined.push(outcome),
                EditState::Unchanged => report.unchanged.push(outcome),
            }
        }
        Ok(report)
    }

    /// Lists every quarantined edit with its validation errors and recovery guidance.
    pub fn quarantine_records(&self) -> Result<Vec<QuarantineRecord>, ConfigError> {
        let directory = self.quarantine_root();
        if !directory.exists() {
            return Ok(Vec::new());
        }
        let mut entries = Vec::new();
        for entry in std::fs::read_dir(&directory).map_err(other_error)? {
            let path = entry.map_err(other_error)?.path();
            let metadata_path = path.join("metadata.json");
            if !metadata_path.exists() {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&metadata_path) else {
                continue;
            };
            let Ok(record) = serde_json::from_str::<QuarantineRecord>(&content) else {
                continue;
            };
            entries.push(record);
        }
        entries.sort_by(|left, right| left.created_at.cmp(&right.created_at));
        Ok(entries)
    }

    /// Reads one quarantined edit with its preserved user content.
    pub fn quarantine_record(
        &self,
        quarantine_id: &str,
    ) -> Result<Option<(QuarantineRecord, Option<String>)>, ConfigError> {
        let directory = self.quarantine_root().join(quarantine_id);
        let metadata_path = directory.join("metadata.json");
        if !metadata_path.exists() {
            return Ok(None);
        }
        let content = std::fs::read_to_string(&metadata_path).map_err(other_error)?;
        let record = serde_json::from_str::<QuarantineRecord>(&content).map_err(other_error)?;
        let preserved = std::fs::read_to_string(directory.join("content.md")).ok();
        Ok(Some((record, preserved)))
    }

    fn capture_one(
        &self,
        observation: &EditObservation,
        reason: Option<&str>,
    ) -> Result<EditOutcome, EditError> {
        let validation = validate_edit(
            &self.repository,
            &self.store,
            &observation.file_path,
            &observation.after,
        );
        if !validation.is_valid() {
            let record = self.quarantine(observation, &validation)?;
            restore_from_head(&self.repository, &observation.file_path)?;
            return Ok(EditOutcome {
                file_path: observation.file_path.clone(),
                object_id: observation.object_id.clone(),
                object_type: observation.object_type.clone(),
                state: EditState::Quarantined,
                proposal_id: None,
                quarantine_id: Some(record.quarantine_id),
                errors: validation.errors,
            });
        }

        let after_hash = sha256_hex(observation.after.as_bytes());
        let open = self.proposals.pending_human_edits(&observation.file_path)?;
        if let Some(existing) = open
            .iter()
            .find(|view| view.validation_hash.as_deref() == Some(after_hash.as_str()))
        {
            return Ok(EditOutcome {
                file_path: observation.file_path.clone(),
                object_id: observation.object_id.clone(),
                object_type: observation.object_type.clone(),
                state: EditState::Unchanged,
                proposal_id: Some(existing.proposal_id.clone()),
                quarantine_id: None,
                errors: Vec::new(),
            });
        }
        for view in open {
            self.proposals
                .obsolete_human_edit(&view.proposal_id, "a newer direct edit superseded it")?;
        }

        let request = HumanEditRequest {
            file_path: observation.file_path.clone(),
            object_id: observation.object_id.clone(),
            object_type: observation.object_type.clone(),
            object_title: object_title_of(&observation.after, &observation.object_id),
            new_object: observation.before.is_none(),
            before_content: observation.before.clone(),
            after_content: observation.after.clone(),
            affected_ids: affected_ids_of(observation),
            validation: validation.clone(),
            base_commit: git::head_commit(&self.repository)?,
            actor: "local-user".to_string(),
            reason: reason.map(|reason| reason.to_string()).unwrap_or_else(|| {
                format!(
                    "Capture the direct edit of {} for review.",
                    observation.file_path
                )
            }),
        };
        let view = self.proposals.create_human_edit(request)?;
        Ok(EditOutcome {
            file_path: observation.file_path.clone(),
            object_id: observation.object_id.clone(),
            object_type: observation.object_type.clone(),
            state: EditState::Proposal,
            proposal_id: Some(view.proposal_id),
            quarantine_id: None,
            errors: Vec::new(),
        })
    }

    /// Preserves an invalid edit in the runtime home and returns its record.
    fn quarantine(
        &self,
        observation: &EditObservation,
        validation: &EditValidation,
    ) -> Result<QuarantineRecord, ConfigError> {
        let quarantine_id = StableId::generate(QUARANTINE_ID_PREFIX)?
            .as_str()
            .to_string();
        let directory = self.quarantine_root().join(&quarantine_id);
        std::fs::create_dir_all(&directory).map_err(other_error)?;
        let content_sha256 = sha256_hex(observation.after.as_bytes());
        let record = QuarantineRecord {
            quarantine_id: quarantine_id.clone(),
            file_path: observation.file_path.clone(),
            object_id: observation.object_id.clone(),
            object_type: observation.object_type.clone(),
            created_at: Utc::now().to_rfc3339(),
            errors: validation.errors.clone(),
            content_sha256,
            restored_from_commit: git::head_commit(&self.repository)?,
            guidance: recovery_guidance(&validation.errors),
            content_file: "content.md".to_string(),
        };
        std::fs::write(directory.join("content.md"), &observation.after).map_err(other_error)?;
        let metadata = serde_json::to_string_pretty(&record).map_err(other_error)?;
        std::fs::write(directory.join("metadata.json"), metadata).map_err(other_error)?;
        Ok(record)
    }

    fn quarantine_root(&self) -> PathBuf {
        self.config.runtime.home.join(QUARANTINE_DIRECTORY)
    }
}

/// Restores one repository-relative path from Git HEAD.
pub fn restore_from_head(repository: &Path, file_path: &str) -> Result<(), ConfigError> {
    let Some(commit) = git::head_commit(repository)? else {
        return Ok(());
    };
    if git::file_at_commit(repository, &commit, file_path)?.is_some() {
        git::restore_from_commit(repository, &commit, file_path)?;
        return Ok(());
    }
    let absolute = repository.join(file_path);
    if absolute.exists() {
        std::fs::remove_file(&absolute).map_err(other_error)?;
    }
    Ok(())
}

/// Returns the recovery guidance for a quarantined edit.
pub fn recovery_guidance(errors: &[ValidationProblem]) -> String {
    let mut guidance = String::from(
        "The edit was quarantined in the runtime home and the authoritative file was restored \
         from Git HEAD. Open the quarantined copy, repair the listed problems, save it back into \
         the Knowledge Base, and run an edit scan again.",
    );
    for error in errors {
        guidance.push_str(&format!("\n- {}: {}", error.rule, error.message));
    }
    guidance
}

/// Validates one direct edit against the governed layout rules.
pub fn validate_edit(
    repository: &Path,
    store: &RuntimeStore,
    file_path: &str,
    content: &str,
) -> EditValidation {
    let mut validation = EditValidation::default();
    match directory_of(file_path).as_str() {
        "wiki" => validate_wiki_page(repository, store, file_path, content, &mut validation),
        "sources" => validate_source_page(repository, store, file_path, content, &mut validation),
        "areas" | "disputes" => {
            validate_plain_page(repository, file_path, content, &mut validation)
        }
        _ => {}
    }
    validation
}

fn validate_wiki_page(
    repository: &Path,
    store: &RuntimeStore,
    file_path: &str,
    content: &str,
    validation: &mut EditValidation,
) {
    let Some((frontmatter_text, body)) = split_frontmatter(content).ok() else {
        validation.error(
            "malformed_frontmatter",
            "the Wiki Page has no YAML frontmatter",
        );
        return;
    };
    let frontmatter: WikiPageFrontmatter = match serde_yaml::from_str(frontmatter_text) {
        Ok(frontmatter) => frontmatter,
        Err(error) => {
            validation.error(
                "malformed_frontmatter",
                format!("the Wiki Page frontmatter is invalid: {error}"),
            );
            return;
        }
    };
    if frontmatter.page_id.trim().is_empty() || frontmatter.title.trim().is_empty() {
        validation.error(
            "malformed_frontmatter",
            "the Wiki Page frontmatter requires a page id and a title",
        );
    }
    if !OBJECT_STATUSES.contains(&frontmatter.status.as_str()) {
        validation.error(
            "invalid_lifecycle",
            format!(
                "the Wiki Page status {} is not one of {}",
                frontmatter.status,
                OBJECT_STATUSES.join(", ")
            ),
        );
    }
    let headings: BTreeSet<String> = split_sections(body)
        .into_iter()
        .map(|(heading, _)| heading)
        .collect();
    for required in WIKI_REQUIRED_SECTIONS {
        if !headings.contains(required) {
            validation.error(
                "invalid_markdown",
                format!("the Wiki Page is missing the {required} section"),
            );
        }
    }
    let Ok(document) = parse_wiki_page(content) else {
        validation.error(
            "invalid_markdown",
            "the Wiki Page body cannot be parsed into Assertions",
        );
        return;
    };
    let corpus = corpus_ids(repository);
    if let Some(other) = corpus.page_ids.get(&frontmatter.page_id)
        && other.as_str() != file_path
    {
        validation.error(
            "duplicate_id",
            format!(
                "the page id {} is already used by {other}",
                frontmatter.page_id
            ),
        );
    }
    let mut seen = HashSet::new();
    for assertion in &document.assertions {
        if !seen.insert(assertion.assertion_id.as_str()) {
            validation.error(
                "duplicate_id",
                format!(
                    "the assertion id {} appears more than once in the Wiki Page",
                    assertion.assertion_id
                ),
            );
        }
        if StableId::parse(&assertion.assertion_id, "as_").is_err() {
            validation.error(
                "invalid_markdown",
                format!(
                    "the assertion id {} is not a typed Stable ID",
                    assertion.assertion_id
                ),
            );
        }
        if let Some(other) = corpus.assertion_ids.get(&assertion.assertion_id)
            && other.as_str() != file_path
        {
            validation.error(
                "duplicate_id",
                format!(
                    "the assertion id {} is already used by {other}",
                    assertion.assertion_id
                ),
            );
        }
        if !ASSERTION_STATUSES.contains(&assertion.status.as_str()) {
            validation.error(
                "invalid_lifecycle",
                format!(
                    "the assertion {} status {} is not one of {}",
                    assertion.assertion_id,
                    assertion.status,
                    ASSERTION_STATUSES.join(", ")
                ),
            );
        }
        validate_evidence(store, assertion, validation);
    }
    if document.assertions.is_empty() {
        validation.warning(
            "empty_page",
            "the Wiki Page holds no Assertions, so it contributes no evidence yet",
        );
    }
    for source in &document.sources {
        if !repository
            .join("sources")
            .join(format!("{}.md", source.source_id))
            .exists()
        {
            validation.error(
                "broken_reference",
                format!("the source {} does not exist", source.source_id),
            );
        }
    }
    for link in wikilinks(body) {
        if link.starts_with("as_") || corpus.page_ids.contains_key(&link) {
            continue;
        }
        if repository
            .join("sources")
            .join(format!("{link}.md"))
            .exists()
        {
            continue;
        }
        validation.error(
            "broken_reference",
            format!("the link {link} does not resolve to a known object"),
        );
    }
}

fn validate_evidence(
    store: &RuntimeStore,
    assertion: &AssertionBlock,
    validation: &mut EditValidation,
) {
    let mut seen = HashSet::new();
    for chunk_id in &assertion.evidence_chunk_ids {
        if !seen.insert(chunk_id.as_str()) {
            validation.error(
                "invalid_citation",
                format!(
                    "the assertion {} cites the chunk {chunk_id} more than once",
                    assertion.assertion_id
                ),
            );
            continue;
        }
        match store.get_chunk(chunk_id) {
            Ok(Some(_)) => {}
            Ok(None) => validation.error(
                "invalid_citation",
                format!(
                    "the assertion {} cites the chunk {chunk_id}, which does not resolve",
                    assertion.assertion_id
                ),
            ),
            Err(error) => validation.error(
                "invalid_citation",
                format!(
                    "the assertion {} cites the chunk {chunk_id}, which cannot be verified: {error}",
                    assertion.assertion_id
                ),
            ),
        }
    }
}

fn validate_source_page(
    repository: &Path,
    store: &RuntimeStore,
    file_path: &str,
    content: &str,
    validation: &mut EditValidation,
) {
    let Some((_, body)) = split_frontmatter(content).ok() else {
        validation.error(
            "malformed_frontmatter",
            "the Source Page has no YAML frontmatter",
        );
        return;
    };
    let manifest = match parse_source_manifest(content) {
        Ok(manifest) => manifest,
        Err(error) => {
            validation.error(
                "malformed_frontmatter",
                format!("the Source Page frontmatter is invalid: {error}"),
            );
            return;
        }
    };
    if manifest.source.source_id.trim().is_empty() || manifest.source.title.trim().is_empty() {
        validation.error(
            "malformed_frontmatter",
            "the Source Page frontmatter requires a source id and a title",
        );
    }
    if !OBJECT_STATUSES.contains(&manifest.source.lifecycle_status.as_str()) {
        validation.error(
            "invalid_lifecycle",
            format!(
                "the Source Page status {} is not one of {}",
                manifest.source.lifecycle_status,
                OBJECT_STATUSES.join(", ")
            ),
        );
    }
    let headings: BTreeSet<String> = split_sections(body)
        .into_iter()
        .map(|(heading, _)| heading)
        .collect();
    for required in SOURCE_REQUIRED_SECTIONS {
        if !headings.contains(required) {
            validation.error(
                "invalid_markdown",
                format!("the Source Page is missing the {required} section"),
            );
        }
    }
    let corpus = corpus_ids(repository);
    if let Some(other) = corpus.source_ids.get(&manifest.source.source_id)
        && other.as_str() != file_path
    {
        validation.error(
            "duplicate_id",
            format!(
                "the source id {} is already used by {other}",
                manifest.source.source_id
            ),
        );
    }
    let mut seen = HashSet::new();
    for candidate in &manifest.source.candidate_assertions {
        if !seen.insert(candidate.candidate_id.as_str()) {
            validation.error(
                "duplicate_id",
                format!(
                    "the candidate id {} appears more than once in the Source Page",
                    candidate.candidate_id
                ),
            );
        }
        if let Err(error) = store.validate_citations(&candidate.citations) {
            validation.error(
                "invalid_citation",
                format!(
                    "the candidate {} evidence does not validate: {error}",
                    candidate.candidate_id
                ),
            );
        }
    }
    if manifest.source.candidate_assertions.is_empty() {
        validation.warning(
            "empty_source",
            "the Source Page holds no Candidate Assertions, so it contributes no evidence yet",
        );
    }
}

fn validate_plain_page(
    repository: &Path,
    file_path: &str,
    content: &str,
    validation: &mut EditValidation,
) {
    let Some((frontmatter_text, body)) = split_frontmatter(content).ok() else {
        validation.error("malformed_frontmatter", "the page has no YAML frontmatter");
        return;
    };
    let value: serde_yaml::Value = match serde_yaml::from_str(frontmatter_text) {
        Ok(value) => value,
        Err(error) => {
            validation.error(
                "malformed_frontmatter",
                format!("the page frontmatter is invalid: {error}"),
            );
            return;
        }
    };
    let title = value.get("title").and_then(|value| value.as_str());
    if title.is_none_or(|title| title.trim().is_empty()) {
        validation.error(
            "malformed_frontmatter",
            "the page frontmatter requires a title",
        );
    }
    let status = value
        .get("status")
        .and_then(|value| value.as_str())
        .unwrap_or("active");
    if !OBJECT_STATUSES.contains(&status) {
        validation.error(
            "invalid_lifecycle",
            format!(
                "the page status {status} is not one of {}",
                OBJECT_STATUSES.join(", ")
            ),
        );
    }
    let corpus = corpus_ids(repository);
    let object_id = Path::new(file_path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(other) = corpus.page_ids.get(&object_id)
        && other.as_str() != file_path
    {
        validation.error(
            "duplicate_id",
            format!("the object id {object_id} is already used by {other}"),
        );
    }
    for link in wikilinks(body) {
        if corpus.page_ids.contains_key(&link) {
            continue;
        }
        if repository
            .join("sources")
            .join(format!("{link}.md"))
            .exists()
        {
            continue;
        }
        validation.error(
            "broken_reference",
            format!("the link {link} does not resolve to a known object"),
        );
    }
}

/// The ids that the rest of the corpus already uses.
#[derive(Debug, Default)]
struct CorpusIds {
    page_ids: HashMap<String, String>,
    source_ids: HashMap<String, String>,
    assertion_ids: HashMap<String, String>,
}

fn corpus_ids(repository: &Path) -> CorpusIds {
    let mut corpus = CorpusIds::default();
    for (directory, is_source) in [
        ("wiki", false),
        ("sources", true),
        ("areas", false),
        ("disputes", false),
    ] {
        let root = repository.join(directory);
        let mut paths = Vec::new();
        collect_markdown_files(&root, &mut paths);
        for path in paths {
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let file_path = relative_path(repository, &path);
            let object_id = object_id_of(&path, &content, &object_type_of(&file_path));
            if is_source {
                corpus.source_ids.insert(object_id, file_path.clone());
            } else {
                corpus.page_ids.insert(object_id, file_path.clone());
            }
            if directory == "wiki" {
                for assertion_id in assertion_ids_of(&content) {
                    corpus.assertion_ids.insert(assertion_id, file_path.clone());
                }
            }
        }
    }
    corpus
}

/// Returns the assertion ids declared inside a Wiki Page body.
fn assertion_ids_of(content: &str) -> Vec<String> {
    content
        .lines()
        .filter_map(|line| line.trim().strip_prefix('^'))
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect()
}

/// Returns every wiki link target inside a Markdown body.
fn wikilinks(body: &str) -> Vec<String> {
    let mut links = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("- [[") else {
            continue;
        };
        let Some(end) = rest.find("]]") else {
            continue;
        };
        let link = &rest[..end];
        let target = link.split_once('|').map(|(id, _)| id).unwrap_or(link);
        let target = target.trim();
        if !target.is_empty() {
            links.push(target.to_string());
        }
    }
    links
}

fn affected_ids_of(observation: &EditObservation) -> Vec<String> {
    let mut ids = vec![observation.object_id.clone()];
    if observation.object_type == "wiki_page" {
        for assertion_id in assertion_ids_of(&observation.after) {
            if !ids.contains(&assertion_id) {
                ids.push(assertion_id);
            }
        }
    }
    ids
}

fn object_title_of(content: &str, fallback: &str) -> String {
    if let Ok((frontmatter_text, _)) = split_frontmatter(content)
        && let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(frontmatter_text)
        && let Some(title) = value.get("title").and_then(|value| value.as_str())
        && !title.trim().is_empty()
    {
        return title.trim().to_string();
    }
    fallback.to_string()
}

fn object_id_of(path: &Path, content: &str, object_type: &str) -> String {
    let key = if object_type == "source_page" {
        "source_id"
    } else {
        "page_id"
    };
    if let Ok((frontmatter_text, _)) = split_frontmatter(content)
        && let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(frontmatter_text)
        && let Some(id) = value.get(key).and_then(|value| value.as_str())
        && !id.trim().is_empty()
    {
        return id.trim().to_string();
    }
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn object_type_of(file_path: &str) -> String {
    match directory_of(file_path).as_str() {
        "wiki" => "wiki_page".to_string(),
        "sources" => "source_page".to_string(),
        "areas" => "area_page".to_string(),
        "disputes" => "dispute_page".to_string(),
        _ => "unknown".to_string(),
    }
}

fn directory_of(file_path: &str) -> String {
    Path::new(file_path)
        .components()
        .next()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn relative_path(repository: &Path, path: &Path) -> String {
    path.strip_prefix(repository)
        .map(|stripped| stripped.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

fn collect_markdown_files(directory: &Path, paths: &mut Vec<PathBuf>) {
    if !directory.exists() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_markdown_files(&path, paths);
            continue;
        }
        if path.extension().is_some_and(|extension| extension == "md") {
            paths.push(path);
        }
    }
}

fn sha256_hex(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    format!("{:x}", hasher.finalize())
}

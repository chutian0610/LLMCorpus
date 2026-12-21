use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    chunks::CitationReference,
    config::Sensitivity,
    markdown::{split_frontmatter, split_sections},
    repo::{ConfigError, other_error, relative_path},
};

pub const DISPUTE_ID_PREFIX: &str = "disp_";
pub const DISPUTE_STATUSES: [&str; 4] = ["open", "resolving", "resolved", "obsolete"];
pub const DISPUTE_OUTCOMES: [&str; 5] = [
    "resolved_for",
    "resolved_against",
    "resolved_synthesis",
    "resolved_temporal",
    "resolved_obsolete",
];

const CONFLICT_SECTION: &str = "## Conflict";
const EVIDENCE_SECTION: &str = "## Evidence";
const TEMPORAL_SECTION: &str = "## Temporal Scope";
const RESOLUTION_SECTION: &str = "## Resolution";
const HISTORY_SECTION: &str = "## Lifecycle History";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisputePageFrontmatter {
    pub dispute_id: String,
    pub title: String,
    pub status: String,
    pub sensitivity: Sensitivity,
    pub side_a_assertion_id: String,
    pub side_b_assertion_id: String,
    #[serde(default)]
    pub resolution: Option<String>,
    #[serde(default)]
    pub selected_assertion_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub citations: Vec<CitationReference>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisputePageDocument {
    pub frontmatter: DisputePageFrontmatter,
    pub conflict: String,
    pub evidence: String,
    pub temporal_scope: String,
    pub resolution: String,
    pub history: Vec<String>,
}

impl DisputePageDocument {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        dispute_id: impl Into<String>,
        title: impl Into<String>,
        side_a_assertion_id: impl Into<String>,
        side_b_assertion_id: impl Into<String>,
        temporal_scope: impl Into<String>,
        citations: Vec<CitationReference>,
        sensitivity: Sensitivity,
        timestamp: impl Into<String>,
    ) -> Self {
        let timestamp = timestamp.into();
        Self {
            frontmatter: DisputePageFrontmatter {
                dispute_id: dispute_id.into(),
                title: title.into(),
                status: "open".to_string(),
                sensitivity,
                side_a_assertion_id: side_a_assertion_id.into(),
                side_b_assertion_id: side_b_assertion_id.into(),
                resolution: None,
                selected_assertion_id: None,
                created_at: timestamp.clone(),
                updated_at: timestamp.clone(),
                citations,
            },
            conflict: String::new(),
            evidence: String::new(),
            temporal_scope: temporal_scope.into(),
            resolution: String::new(),
            history: vec![format!("created: {timestamp}")],
        }
    }

    pub fn contains_pair(&self, side_a: &str, side_b: &str) -> bool {
        (self.frontmatter.side_a_assertion_id == side_a
            && self.frontmatter.side_b_assertion_id == side_b)
            || (self.frontmatter.side_a_assertion_id == side_b
                && self.frontmatter.side_b_assertion_id == side_a)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct DisputeView {
    pub dispute_id: String,
    pub title: String,
    pub status: String,
    pub sensitivity: Sensitivity,
    pub side_a_assertion_id: String,
    pub side_b_assertion_id: String,
    pub resolution: Option<String>,
    pub selected_assertion_id: Option<String>,
    pub citations: Vec<CitationReference>,
    pub conflict: String,
    pub evidence: String,
    pub temporal_scope: String,
    pub resolution_note: String,
    pub history: Vec<String>,
    pub file_path: String,
    pub created_at: String,
    pub updated_at: String,
}

pub fn dispute_page_path(repository: &Path, dispute_id: &str) -> PathBuf {
    repository.join("disputes").join(format!("{dispute_id}.md"))
}

pub fn list_dispute_documents(repository: &Path) -> Result<Vec<DisputePageDocument>, ConfigError> {
    let directory = repository.join("disputes");
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(&directory).map_err(other_error)? {
        let path = entry.map_err(other_error)?.path();
        if path.extension().is_some_and(|extension| extension == "md") {
            paths.push(path);
        }
    }
    paths.sort();
    let mut documents = Vec::new();
    for path in paths {
        let content = std::fs::read_to_string(&path).map_err(other_error)?;
        documents.push(parse_dispute_page(&content)?);
    }
    Ok(documents)
}

pub fn parse_dispute_page(content: &str) -> Result<DisputePageDocument, ConfigError> {
    let (frontmatter_text, body) = split_frontmatter(content)?;
    let frontmatter: DisputePageFrontmatter =
        serde_yaml::from_str(frontmatter_text).map_err(other_error)?;
    validate_frontmatter(&frontmatter)?;
    let sections = split_sections(body);
    let section = |name: &str| {
        sections
            .iter()
            .find(|(heading, _)| heading == name)
            .map(|(_, content)| content.trim().to_string())
            .unwrap_or_default()
    };
    let history = section(HISTORY_SECTION)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && *line != "_None_")
        .map(|line| line.trim_start_matches("- ").to_string())
        .collect();
    Ok(DisputePageDocument {
        frontmatter,
        conflict: section(CONFLICT_SECTION),
        evidence: section(EVIDENCE_SECTION),
        temporal_scope: section(TEMPORAL_SECTION),
        resolution: section(RESOLUTION_SECTION),
        history,
    })
}

pub fn render_dispute_page(document: &DisputePageDocument) -> String {
    let frontmatter = serde_yaml::to_string(&document.frontmatter)
        .map_err(other_error)
        .unwrap_or_default();
    let mut page = format!(
        "---\n{}\n---\n\n# {}\n\n{CONFLICT_SECTION}\n\n{}\n\n{EVIDENCE_SECTION}\n\n{}\n\n{TEMPORAL_SECTION}\n\n{}\n\n{RESOLUTION_SECTION}\n\n{}\n\n",
        frontmatter.trim_end(),
        document.frontmatter.title,
        document.conflict.trim(),
        document.evidence.trim(),
        document.temporal_scope.trim(),
        document.resolution.trim(),
    );
    page.push_str(&format!("\n{HISTORY_SECTION}\n"));
    if document.history.is_empty() {
        page.push_str("\n_None_\n");
    } else {
        page.push('\n');
        for entry in &document.history {
            page.push_str(&format!("- {entry}\n"));
        }
    }
    page
}

pub fn dispute_view(document: &DisputePageDocument, repository: &Path) -> DisputeView {
    let path = dispute_page_path(repository, &document.frontmatter.dispute_id);
    DisputeView {
        dispute_id: document.frontmatter.dispute_id.clone(),
        title: document.frontmatter.title.clone(),
        status: document.frontmatter.status.clone(),
        sensitivity: document.frontmatter.sensitivity,
        side_a_assertion_id: document.frontmatter.side_a_assertion_id.clone(),
        side_b_assertion_id: document.frontmatter.side_b_assertion_id.clone(),
        resolution: document.frontmatter.resolution.clone(),
        selected_assertion_id: document.frontmatter.selected_assertion_id.clone(),
        citations: document.frontmatter.citations.clone(),
        conflict: document.conflict.clone(),
        evidence: document.evidence.clone(),
        temporal_scope: document.temporal_scope.clone(),
        resolution_note: document.resolution.clone(),
        history: document.history.clone(),
        file_path: relative_path(repository, &path),
        created_at: document.frontmatter.created_at.clone(),
        updated_at: document.frontmatter.updated_at.clone(),
    }
}

fn validate_frontmatter(frontmatter: &DisputePageFrontmatter) -> Result<(), ConfigError> {
    if !frontmatter.dispute_id.starts_with(DISPUTE_ID_PREFIX)
        || frontmatter.dispute_id.len() <= DISPUTE_ID_PREFIX.len()
    {
        return Err(other_error("Dispute Page requires a disp_ stable id"));
    }
    if frontmatter.title.trim().is_empty() {
        return Err(other_error("Dispute Page requires a title"));
    }
    if !DISPUTE_STATUSES.contains(&frontmatter.status.as_str()) {
        return Err(other_error(format!(
            "Dispute status {} is outside the controlled lifecycle",
            frontmatter.status
        )));
    }
    if let Some(resolution) = &frontmatter.resolution
        && !DISPUTE_OUTCOMES.contains(&resolution.as_str())
    {
        return Err(other_error(format!(
            "Dispute resolution {} is outside the controlled vocabulary",
            resolution
        )));
    }
    if frontmatter.side_a_assertion_id.trim().is_empty()
        || frontmatter.side_b_assertion_id.trim().is_empty()
        || frontmatter.side_a_assertion_id == frontmatter.side_b_assertion_id
    {
        return Err(other_error("Dispute requires two distinct assertion sides"));
    }
    if let Some(selected) = &frontmatter.selected_assertion_id
        && selected != &frontmatter.side_a_assertion_id
        && selected != &frontmatter.side_b_assertion_id
    {
        return Err(other_error(
            "selected_assertion_id must be one of the dispute sides",
        ));
    }
    if frontmatter.created_at.trim().is_empty() || frontmatter.updated_at.trim().is_empty() {
        return Err(other_error(
            "Dispute Page requires created_at and updated_at",
        ));
    }
    if frontmatter.citations.is_empty() {
        return Err(other_error("Dispute Page requires at least one citation"));
    }
    for citation in &frontmatter.citations {
        if citation.chunk_set_id.trim().is_empty()
            || citation.chunk_id.trim().is_empty()
            || citation.content_sha256.trim().is_empty()
        {
            return Err(other_error(
                "Dispute citations require complete chunk identity",
            ));
        }
    }
    Ok(())
}

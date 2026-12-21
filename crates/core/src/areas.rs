use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    edits::OBJECT_STATUSES,
    markdown::{split_frontmatter, split_sections},
    repo::{ConfigError, other_error, relative_path},
};

pub const AREA_ID_PREFIX: &str = "area_";

const PURPOSE_SECTION: &str = "## Purpose";
const CRITERIA_SECTION: &str = "## Inclusion Criteria";
const RELATED_SECTION: &str = "## Related Pages";
const LINEAGE_SECTION: &str = "## Candidate Lineage";
const HISTORY_SECTION: &str = "## Lifecycle History";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaPageFrontmatter {
    pub area_id: String,
    pub title: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub sensitivity: crate::config::Sensitivity,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaPageLink {
    pub object_id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AreaLineageEntry {
    pub candidate_area_id: String,
    pub source_id: String,
    pub extraction_record_id: String,
    pub confidence: f64,
    pub promoted_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AreaPageDocument {
    pub frontmatter: AreaPageFrontmatter,
    pub purpose: String,
    pub inclusion_criteria: String,
    pub related_pages: Vec<AreaPageLink>,
    pub candidate_lineage: Vec<AreaLineageEntry>,
    pub history: Vec<String>,
}

impl AreaPageDocument {
    pub fn new(
        area_id: impl Into<String>,
        title: impl Into<String>,
        aliases: Vec<String>,
        inclusion_criteria: impl Into<String>,
        sensitivity: crate::config::Sensitivity,
        timestamp: impl Into<String>,
    ) -> Self {
        let timestamp = timestamp.into();
        Self {
            frontmatter: AreaPageFrontmatter {
                area_id: area_id.into(),
                title: title.into(),
                aliases,
                sensitivity,
                status: "active".to_string(),
                created_at: timestamp.clone(),
                updated_at: timestamp.clone(),
            },
            purpose: String::new(),
            inclusion_criteria: inclusion_criteria.into(),
            related_pages: Vec::new(),
            candidate_lineage: Vec::new(),
            history: vec![format!("created: {timestamp}")],
        }
    }

    pub fn matches_name(&self, value: &str) -> bool {
        let value = normalize_name(value);
        normalize_name(&self.frontmatter.title) == value
            || self
                .frontmatter
                .aliases
                .iter()
                .any(|alias| normalize_name(alias) == value)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct AreaView {
    pub area_id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub status: String,
    pub sensitivity: crate::config::Sensitivity,
    pub inclusion_criteria: String,
    pub related_pages: Vec<AreaPageLink>,
    pub candidate_lineage: Vec<AreaLineageEntry>,
    pub history: Vec<String>,
    pub file_path: String,
    pub created_at: String,
    pub updated_at: String,
}

pub fn area_page_path(repository: &Path, area_id: &str) -> PathBuf {
    repository.join("areas").join(format!("{area_id}.md"))
}

pub fn list_area_documents(repository: &Path) -> Result<Vec<AreaPageDocument>, ConfigError> {
    let directory = repository.join("areas");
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
        documents.push(parse_area_page(&content)?);
    }
    Ok(documents)
}

pub fn parse_area_page(content: &str) -> Result<AreaPageDocument, ConfigError> {
    let (frontmatter_text, body) = split_frontmatter(content)?;
    let frontmatter: AreaPageFrontmatter =
        serde_yaml::from_str(frontmatter_text).map_err(other_error)?;
    if frontmatter.area_id.trim().is_empty() || frontmatter.title.trim().is_empty() {
        return Err(other_error(
            "Area Page frontmatter requires an area id and a title",
        ));
    }
    if !OBJECT_STATUSES.contains(&frontmatter.status.as_str()) {
        return Err(other_error(format!(
            "Area Page status {} is outside the controlled lifecycle",
            frontmatter.status
        )));
    }
    if frontmatter.created_at.trim().is_empty() || frontmatter.updated_at.trim().is_empty() {
        return Err(other_error(
            "Area Page frontmatter requires created_at and updated_at",
        ));
    }
    let sections = split_sections(body);
    let section = |name: &str| {
        sections
            .iter()
            .find(|(heading, _)| heading == name)
            .map(|(_, content)| content.trim().to_string())
            .unwrap_or_default()
    };
    let related_pages = section(RELATED_SECTION)
        .lines()
        .filter_map(parse_related_link)
        .collect();
    let candidate_lineage = parse_lineage_entries(&section(LINEAGE_SECTION));
    let history = section(HISTORY_SECTION)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && *line != "_None_")
        .map(|line| line.trim_start_matches("- ").to_string())
        .collect::<Vec<_>>();
    Ok(AreaPageDocument {
        frontmatter,
        purpose: section(PURPOSE_SECTION),
        inclusion_criteria: section(CRITERIA_SECTION),
        related_pages,
        candidate_lineage,
        history,
    })
}

pub fn render_area_page(document: &AreaPageDocument) -> String {
    let frontmatter = serde_yaml::to_string(&document.frontmatter)
        .map_err(other_error)
        .unwrap_or_default();
    let mut page = format!(
        "---\n{}\n---\n\n# {}\n\n{PURPOSE_SECTION}\n\n{}\n\n{CRITERIA_SECTION}\n\n{}\n\n",
        frontmatter.trim_end(),
        document.frontmatter.title,
        document.purpose.trim(),
        document.inclusion_criteria.trim(),
    );
    page.push_str(&render_links(RELATED_SECTION, &document.related_pages));
    page.push_str(&render_lineage(
        LINEAGE_SECTION,
        &document.candidate_lineage,
    ));
    page.push_str(&render_history(HISTORY_SECTION, &document.history));
    page
}

pub fn area_view(document: &AreaPageDocument, repository: &Path) -> Result<AreaView, ConfigError> {
    let path = area_page_path(repository, &document.frontmatter.area_id);
    Ok(AreaView {
        area_id: document.frontmatter.area_id.clone(),
        title: document.frontmatter.title.clone(),
        aliases: document.frontmatter.aliases.clone(),
        status: document.frontmatter.status.clone(),
        sensitivity: document.frontmatter.sensitivity,
        inclusion_criteria: document.inclusion_criteria.clone(),
        related_pages: document.related_pages.clone(),
        candidate_lineage: document.candidate_lineage.clone(),
        history: document.history.clone(),
        file_path: relative_path(repository, &path),
        created_at: document.frontmatter.created_at.clone(),
        updated_at: document.frontmatter.updated_at.clone(),
    })
}

fn render_links(section: &str, links: &[AreaPageLink]) -> String {
    let mut output = format!("\n{section}\n");
    if links.is_empty() {
        output.push_str("\n_None_\n");
    } else {
        output.push('\n');
        for link in links {
            output.push_str(&format!("- [[{}|{}]]\n", link.object_id, link.title));
        }
    }
    output
}

fn render_lineage(section: &str, lineage: &[AreaLineageEntry]) -> String {
    let mut output = format!("\n{section}\n");
    if lineage.is_empty() {
        output.push_str("\n_None_\n");
    } else {
        output.push('\n');
        for entry in lineage {
            output.push_str(&format!(
                "- candidate: `{}`\n  source: `{}`\n  extraction: `{}`\n  confidence: {:.2}\n  promoted_at: {}\n",
                entry.candidate_area_id,
                entry.source_id,
                entry.extraction_record_id,
                entry.confidence,
                entry.promoted_at
            ));
        }
    }
    output
}

fn render_history(section: &str, history: &[String]) -> String {
    let mut output = format!("\n{section}\n");
    if history.is_empty() {
        output.push_str("\n_None_\n");
    } else {
        output.push('\n');
        for entry in history {
            output.push_str(&format!("- {entry}\n"));
        }
    }
    output
}

fn parse_related_link(line: &str) -> Option<AreaPageLink> {
    let line = line.trim();
    let body = line.strip_prefix("- ")?;
    let (id, title) = body.split_once('|')?;
    let title = title.trim_end_matches("]]").trim();
    Some(AreaPageLink {
        object_id: id.trim().trim_start_matches('[').to_string(),
        title: title.to_string(),
    })
}

fn parse_lineage_entries(content: &str) -> Vec<AreaLineageEntry> {
    content
        .split("- candidate: `")
        .skip(1)
        .filter_map(|entry| {
            let candidate_area_id = entry.split('`').next()?.to_string();
            let field = |prefix: &str| {
                entry
                    .lines()
                    .find_map(|line| line.trim().strip_prefix(prefix))
                    .map(str::trim)
                    .map(str::to_string)
            };
            let confidence = entry
                .lines()
                .find_map(|line| line.trim().strip_prefix("confidence: "))
                .and_then(|value| value.trim().parse().ok())
                .unwrap_or_default();
            Some(AreaLineageEntry {
                candidate_area_id,
                source_id: field("source: `")
                    .map(|value| value.trim_end_matches('`').to_string())
                    .unwrap_or_default(),
                extraction_record_id: field("extraction: `")
                    .map(|value| value.trim_end_matches('`').to_string())
                    .unwrap_or_default(),
                confidence,
                promoted_at: field("promoted_at: ").unwrap_or_default(),
            })
        })
        .collect()
}

fn normalize_name(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

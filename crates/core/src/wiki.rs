use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    config::Sensitivity,
    markdown::{split_frontmatter, split_sections},
    repo::{ConfigError, other_error},
};

pub const ASSERTIONS_SECTION: &str = "## Assertions";
pub const SUMMARY_SECTION: &str = "## Summary";
pub const SOURCES_SECTION: &str = "## Sources";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiPageFrontmatter {
    pub page_id: String,
    pub title: String,
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default)]
    pub primary_area: Option<String>,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub sensitivity: Sensitivity,
    #[serde(default = "default_status")]
    pub status: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssertionBlock {
    pub assertion_id: String,
    pub label: String,
    pub text: String,
    pub candidate_id: Option<String>,
    pub source_id: Option<String>,
    pub status: String,
    pub evidence_chunk_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiPageDocument {
    pub frontmatter: WikiPageFrontmatter,
    pub summary: String,
    pub assertions: Vec<AssertionBlock>,
    pub sources: Vec<WikiPageSource>,
    pub tail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WikiPageSource {
    pub source_id: String,
    pub title: String,
}

impl WikiPageDocument {
    pub fn new(
        page_id: impl Into<String>,
        title: impl Into<String>,
        summary: impl Into<String>,
        sensitivity: Sensitivity,
        timestamp: impl Into<String>,
    ) -> Self {
        let timestamp = timestamp.into();
        Self {
            frontmatter: WikiPageFrontmatter {
                page_id: page_id.into(),
                title: title.into(),
                language: "en".to_string(),
                primary_area: None,
                topics: Vec::new(),
                sensitivity,
                status: "active".to_string(),
                created_at: timestamp.clone(),
                updated_at: timestamp,
            },
            summary: summary.into(),
            assertions: Vec::new(),
            sources: Vec::new(),
            tail: default_tail(),
        }
    }

    pub fn find_assertion(&self, assertion_id: &str) -> Option<&AssertionBlock> {
        self.assertions
            .iter()
            .find(|assertion| assertion.assertion_id == assertion_id)
    }

    pub fn find_assertion_mut(&mut self, assertion_id: &str) -> Option<&mut AssertionBlock> {
        self.assertions
            .iter_mut()
            .find(|assertion| assertion.assertion_id == assertion_id)
    }

    pub fn contains_text(&self, text: &str) -> bool {
        let normalized = normalize(text);
        self.assertions
            .iter()
            .any(|assertion| normalize(&assertion.text) == normalized)
    }
}

pub fn wiki_page_path(repository: &Path, page_id: &str) -> PathBuf {
    repository.join("wiki").join(format!("{page_id}.md"))
}

/// Lists every Wiki Page of the Knowledge Base in a stable order.
pub fn list_wiki_documents(repository: &Path) -> Result<Vec<WikiPageDocument>, ConfigError> {
    let directory = repository.join("wiki");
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
        documents.push(parse_wiki_page(&content)?);
    }
    Ok(documents)
}

pub fn parse_wiki_page(content: &str) -> Result<WikiPageDocument, ConfigError> {
    let (frontmatter_text, body) = split_frontmatter(content)?;
    let frontmatter: WikiPageFrontmatter =
        serde_yaml::from_str(frontmatter_text).map_err(other_error)?;
    if frontmatter.page_id.trim().is_empty() || frontmatter.title.trim().is_empty() {
        return Err(other_error(
            "Wiki Page frontmatter requires a page id and a title",
        ));
    }
    let sections = split_sections(body);
    let summary = sections
        .iter()
        .find(|(heading, _)| heading == SUMMARY_SECTION)
        .map(|(_, content)| content.trim().to_string())
        .unwrap_or_default();
    let assertions = sections
        .iter()
        .find(|(heading, _)| heading == ASSERTIONS_SECTION)
        .map(|(_, content)| parse_assertion_blocks(content))
        .transpose()?
        .unwrap_or_default();
    const MAX_ASSERTION_TEXT_CHARS: usize = 16_384;
    for assertion in &assertions {
        if assertion.text.chars().count() > MAX_ASSERTION_TEXT_CHARS {
            return Err(other_error(format!(
                "Assertion {} exceeds the {} character limit",
                assertion.assertion_id, MAX_ASSERTION_TEXT_CHARS
            )));
        }
    }
    let sources = sections
        .iter()
        .find(|(heading, _)| heading == SOURCES_SECTION)
        .map(|(_, content)| parse_source_links(content))
        .unwrap_or_default();
    let tail = render_tail(&sections);
    Ok(WikiPageDocument {
        frontmatter,
        summary,
        assertions,
        sources,
        tail,
    })
}

pub fn render_wiki_page(document: &WikiPageDocument) -> String {
    let frontmatter = serde_yaml::to_string(&document.frontmatter)
        .map_err(other_error)
        .unwrap_or_default();
    let mut page = format!("---\n{}\n---\n\n", frontmatter.trim_end());
    page.push_str(&format!("# {}\n\n", document.frontmatter.title));
    page.push_str(&format!(
        "{SUMMARY_SECTION}\n\n{}\n\n",
        document.summary.trim()
    ));
    page.push_str(&format!("{ASSERTIONS_SECTION}\n\n"));
    if document.assertions.is_empty() {
        page.push_str("_None_\n\n");
    } else {
        for assertion in &document.assertions {
            page.push_str(&render_assertion(assertion));
        }
    }
    page.push_str(document.tail.trim_end());
    page.push_str("\n\n");
    page.push_str(&format!("{SOURCES_SECTION}\n\n"));
    if document.sources.is_empty() {
        page.push_str("_None_\n");
    } else {
        for source in &document.sources {
            page.push_str(&format!("- [[{}|{}]]\n", source.source_id, source.title));
        }
    }
    page
}

pub fn render_assertion(assertion: &AssertionBlock) -> String {
    let mut block = format!("### {}\n\n{}\n\n", assertion.label, assertion.text.trim());
    if let Some(candidate_id) = &assertion.candidate_id {
        block.push_str(&format!("- candidate: `{candidate_id}`\n"));
    }
    if let Some(source_id) = &assertion.source_id {
        block.push_str(&format!("- source: `{source_id}`\n"));
    }
    block.push_str(&format!("- status: {}\n", assertion.status));
    if !assertion.evidence_chunk_ids.is_empty() {
        let evidence = assertion
            .evidence_chunk_ids
            .iter()
            .map(|chunk_id| format!("`{chunk_id}`"))
            .collect::<Vec<_>>()
            .join(", ");
        block.push_str(&format!("- evidence: {evidence}\n"));
    }
    block.push_str(&format!("\n^{}\n\n", assertion.assertion_id));
    block
}

pub fn assertion_label(text: &str) -> String {
    let mut label = String::new();
    for word in text.split_whitespace() {
        if label.is_empty() {
            label.push_str(word);
        } else if label.len() + word.len() < 60 {
            label.push(' ');
            label.push_str(word);
        } else {
            break;
        }
    }
    if label.is_empty() {
        "Assertion".to_string()
    } else {
        label
    }
}

fn parse_assertion_blocks(content: &str) -> Result<Vec<AssertionBlock>, ConfigError> {
    let mut blocks = Vec::new();
    let mut label: Option<String> = None;
    let mut body: Vec<&str> = Vec::new();
    flush(&mut label, &mut body, &mut blocks);
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix("### ") {
            flush(&mut label, &mut body, &mut blocks);
            label = Some(heading.trim().to_string());
            continue;
        }
        if trimmed.starts_with("## ") {
            flush(&mut label, &mut body, &mut blocks);
            label = None;
            continue;
        }
        if label.is_some() {
            body.push(line);
        }
    }
    flush(&mut label, &mut body, &mut blocks);
    Ok(blocks)
}

fn flush(label: &mut Option<String>, body: &mut Vec<&str>, blocks: &mut Vec<AssertionBlock>) {
    let Some(label) = label.take() else {
        body.clear();
        return;
    };
    let assertion_id = body
        .iter()
        .rev()
        .find_map(|line| line.trim().strip_prefix('^'))
        .map(str::to_string);
    let Some(assertion_id) = assertion_id else {
        body.clear();
        return;
    };
    let mut text_lines = Vec::new();
    let mut candidate_id = None;
    let mut source_id = None;
    let mut status = "active".to_string();
    let mut evidence_chunk_ids = Vec::new();
    for line in body.iter() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('^') {
            continue;
        }
        if let Some(metadata) = trimmed.strip_prefix("- ") {
            let (key, value) = metadata.split_once(':').unwrap_or((metadata, ""));
            let value = value.trim().trim_matches('`').to_string();
            match key.trim() {
                "candidate" => candidate_id = Some(value),
                "source" => source_id = Some(value),
                "status" => status = value,
                "evidence" => {
                    evidence_chunk_ids = value
                        .split(',')
                        .map(|chunk_id| chunk_id.trim().trim_matches('`').to_string())
                        .filter(|chunk_id| !chunk_id.is_empty())
                        .collect()
                }
                _ => {}
            }
            continue;
        }
        text_lines.push(trimmed);
    }
    blocks.push(AssertionBlock {
        assertion_id,
        label,
        text: text_lines.join(" "),
        candidate_id,
        source_id,
        status,
        evidence_chunk_ids,
    });
    body.clear();
}

fn render_tail(sections: &[(String, String)]) -> String {
    let mut tail = String::new();
    for (heading, content) in sections {
        if heading == SUMMARY_SECTION || heading == ASSERTIONS_SECTION || heading == SOURCES_SECTION
        {
            continue;
        }
        tail.push_str(heading);
        tail.push('\n');
        tail.push_str(content.trim_end());
        tail.push_str("\n\n");
    }
    if tail.is_empty() {
        tail.push_str(&default_tail());
    }
    tail
}

fn default_tail() -> String {
    "## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n".to_string()
}

fn parse_source_links(content: &str) -> Vec<WikiPageSource> {
    let mut sources = Vec::new();
    for line in content.lines() {
        let Some(rest) = line.trim().strip_prefix("- [[") else {
            continue;
        };
        let Some(end) = rest.find("]]") else {
            continue;
        };
        let link = &rest[..end];
        let (source_id, title) = match link.split_once('|') {
            Some((source_id, title)) => (source_id.trim(), title.trim()),
            None => (link.trim(), link.trim()),
        };
        if source_id.is_empty() {
            continue;
        }
        sources.push(WikiPageSource {
            source_id: source_id.to_string(),
            title: title.to_string(),
        });
    }
    sources
}

fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn default_language() -> String {
    "en".to_string()
}

fn default_status() -> String {
    "active".to_string()
}

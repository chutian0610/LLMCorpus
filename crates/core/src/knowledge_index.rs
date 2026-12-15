use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{
    config::Sensitivity,
    proposals::{AssertionRecord, CandidateRecord, ObjectRecord},
    reading::source_documents,
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
    search::SearchDocument,
    wiki::{WikiPageDocument, parse_wiki_page},
};

#[derive(Debug, Clone, Serialize, Default)]
pub struct RebuildReport {
    pub wiki_page_count: usize,
    pub assertion_count: usize,
    pub source_count: usize,
    pub candidate_count: usize,
    pub search_document_count: usize,
}

/// Rebuilds the derived knowledge and search indexes from the authoritative Markdown.
pub struct KnowledgeIndex {
    repository: PathBuf,
    store: RuntimeStore,
}

impl KnowledgeIndex {
    pub fn new(repository: impl Into<PathBuf>, store: RuntimeStore) -> Self {
        Self {
            repository: repository.into(),
            store,
        }
    }

    /// Rebuilds every derived knowledge projection from the Git-authoritative files.
    pub fn rebuild(&self) -> Result<RebuildReport, ConfigError> {
        self.store.clear_knowledge_projections()?;
        self.store.clear_search_index()?;
        let mut report = RebuildReport::default();

        let sources = source_documents(&self.repository)?;
        let mut candidates_by_id = std::collections::HashMap::new();
        for manifest in &sources {
            self.store.save_source(&manifest.source)?;
            report.source_count += 1;
            for candidate in &manifest.source.candidate_assertions {
                self.store.save_candidate(&CandidateRecord {
                    candidate_id: candidate.candidate_id.clone(),
                    kind: "assertion".to_string(),
                    source_id: manifest.source.source_id.clone(),
                    extraction_id: candidate.extraction_record_id.clone(),
                    status: candidate.lifecycle_status.clone(),
                    proposal_id: None,
                    confidence: candidate.confidence,
                })?;
                candidates_by_id.insert(candidate.candidate_id.clone(), candidate.clone());
                report.candidate_count += 1;
            }
            let title = manifest.source.title.clone();
            let pending_candidates = manifest
                .source
                .candidate_assertions
                .iter()
                .filter(|candidate| candidate.lifecycle_status != "accepted")
                .map(|candidate| candidate.text.clone())
                .collect::<Vec<_>>()
                .join("\n");
            let body = format!(
                "{}\n\n{}\n{}",
                manifest.source.summary,
                manifest.source.key_points.join("\n"),
                pending_candidates
            );
            self.store.upsert_search_document(&SearchDocument {
                object_id: manifest.source.source_id.clone(),
                object_type: "source_page".to_string(),
                title: title.clone(),
                body,
                sensitivity: Sensitivity::LocalOnly,
                lifecycle_status: manifest.source.lifecycle_status.clone(),
                page_id: None,
                source_id: Some(manifest.source.source_id.clone()),
                area_id: None,
                topics: Vec::new(),
                evidence_chunk_ids: Vec::new(),
                updated_at: manifest.source.updated_at.clone(),
            })?;
        }

        for document in self.wiki_documents()? {
            let page_id = document.frontmatter.page_id.clone();
            let path = self.repository.join("wiki").join(format!("{page_id}.md"));
            let markdown = std::fs::read_to_string(&path).map_err(other_error)?;
            self.store.save_object(&ObjectRecord {
                object_id: page_id.clone(),
                object_type: "wiki_page".to_string(),
                file_path: relative_path(&self.repository, &path),
                title: document.frontmatter.title.clone(),
                status: document.frontmatter.status.clone(),
                sensitivity: Some(document.frontmatter.sensitivity),
                updated_at: document.frontmatter.updated_at.clone(),
                content_hash: content_hash(markdown.as_bytes()),
            })?;
            report.wiki_page_count += 1;
            let assertion_texts = document
                .assertions
                .iter()
                .map(|assertion| assertion.text.clone())
                .collect::<Vec<_>>()
                .join("\n");
            self.store.upsert_search_document(&SearchDocument {
                object_id: page_id.clone(),
                object_type: "wiki_page".to_string(),
                title: document.frontmatter.title.clone(),
                body: format!("{}\n{}", document.summary, assertion_texts),
                sensitivity: document.frontmatter.sensitivity,
                lifecycle_status: document.frontmatter.status.clone(),
                page_id: Some(page_id.clone()),
                source_id: None,
                area_id: document.frontmatter.primary_area.clone(),
                topics: document.frontmatter.topics.clone(),
                evidence_chunk_ids: Vec::new(),
                updated_at: document.frontmatter.updated_at.clone(),
            })?;
            for assertion in &document.assertions {
                let candidate = assertion
                    .candidate_id
                    .as_ref()
                    .and_then(|candidate_id| candidates_by_id.get(candidate_id));
                let citations = candidate
                    .map(|candidate| candidate.citations.to_vec())
                    .unwrap_or_default();
                let evidence_chunk_ids = if citations.is_empty() {
                    assertion.evidence_chunk_ids.clone()
                } else {
                    citations
                        .iter()
                        .map(|citation| citation.chunk_id.clone())
                        .collect()
                };
                self.store.save_assertion(&AssertionRecord {
                    assertion_id: assertion.assertion_id.clone(),
                    page_id: page_id.clone(),
                    candidate_id: assertion.candidate_id.clone(),
                    source_id: assertion.source_id.clone(),
                    label: assertion.label.clone(),
                    text: assertion.text.clone(),
                    status: assertion.status.clone(),
                    confidence: candidate.map(|candidate| candidate.confidence),
                    classification: candidate.map(|candidate| candidate.classification.clone()),
                    evidence_chunk_ids: evidence_chunk_ids.clone(),
                    citations,
                    created_at: document.frontmatter.created_at.clone(),
                    updated_at: document.frontmatter.updated_at.clone(),
                })?;
                self.store.save_object(&ObjectRecord {
                    object_id: assertion.assertion_id.clone(),
                    object_type: "assertion".to_string(),
                    file_path: relative_path(&self.repository, &path),
                    title: assertion.label.clone(),
                    status: assertion.status.clone(),
                    sensitivity: Some(document.frontmatter.sensitivity),
                    updated_at: document.frontmatter.updated_at.clone(),
                    content_hash: content_hash(assertion.text.as_bytes()),
                })?;
                self.store.upsert_search_document(&SearchDocument {
                    object_id: assertion.assertion_id.clone(),
                    object_type: "assertion".to_string(),
                    title: assertion.label.clone(),
                    body: assertion.text.clone(),
                    sensitivity: document.frontmatter.sensitivity,
                    lifecycle_status: effective_status(
                        &assertion.status,
                        &document.frontmatter.status,
                    ),
                    page_id: Some(page_id.clone()),
                    source_id: assertion.source_id.clone(),
                    area_id: document.frontmatter.primary_area.clone(),
                    topics: document.frontmatter.topics.clone(),
                    evidence_chunk_ids,
                    updated_at: document.frontmatter.updated_at.clone(),
                })?;
                report.assertion_count += 1;
            }
        }

        self.index_area_and_dispute_pages()?;
        report.search_document_count = self.store.search_document_count()?;
        Ok(report)
    }

    fn index_area_and_dispute_pages(&self) -> Result<(), ConfigError> {
        for (directory, object_type) in [("areas", "area_page"), ("disputes", "dispute_page")] {
            let path = self.repository.join(directory);
            if !path.exists() {
                continue;
            }
            let mut paths = Vec::new();
            for entry in std::fs::read_dir(&path).map_err(other_error)? {
                let entry_path = entry.map_err(other_error)?.path();
                if entry_path
                    .extension()
                    .is_some_and(|extension| extension == "md")
                {
                    paths.push(entry_path);
                }
            }
            paths.sort();
            for file in paths {
                let markdown = std::fs::read_to_string(&file).map_err(other_error)?;
                let Some((frontmatter, body)) = split_frontmatter(&markdown) else {
                    continue;
                };
                let Ok(value) = serde_yaml::from_str::<serde_yaml::Value>(frontmatter) else {
                    continue;
                };
                let object_id = file
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let title = value
                    .get("title")
                    .and_then(|value| value.as_str())
                    .unwrap_or(&object_id)
                    .to_string();
                let status = value
                    .get("status")
                    .and_then(|value| value.as_str())
                    .unwrap_or("active")
                    .to_string();
                let updated_at = value
                    .get("updated_at")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                self.store.save_object(&ObjectRecord {
                    object_id: object_id.clone(),
                    object_type: object_type.to_string(),
                    file_path: relative_path(&self.repository, &file),
                    title: title.clone(),
                    status: status.clone(),
                    sensitivity: None,
                    updated_at: updated_at.clone(),
                    content_hash: content_hash(markdown.as_bytes()),
                })?;
                self.store.upsert_search_document(&SearchDocument {
                    object_id,
                    object_type: object_type.to_string(),
                    title,
                    body: body.trim().to_string(),
                    sensitivity: Sensitivity::LocalOnly,
                    lifecycle_status: status,
                    page_id: None,
                    source_id: None,
                    area_id: None,
                    topics: Vec::new(),
                    evidence_chunk_ids: Vec::new(),
                    updated_at,
                })?;
            }
        }
        Ok(())
    }

    fn wiki_documents(&self) -> Result<Vec<WikiPageDocument>, ConfigError> {
        let directory = self.repository.join("wiki");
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
}

/// An Assertion is only searchable when both it and its Canonical Wiki Page are.
fn effective_status(assertion_status: &str, page_status: &str) -> String {
    if assertion_status == "active" {
        page_status.to_string()
    } else {
        assertion_status.to_string()
    }
}

fn split_frontmatter(content: &str) -> Option<(&str, &str)> {
    let content = content.trim_start();
    let rest = content.strip_prefix("---\n")?;
    let end = rest.find("\n---")?;
    Some((&rest[..end], rest[end + 4..].trim_start_matches('\n')))
}

fn relative_path(repository: &Path, path: &Path) -> String {
    path.strip_prefix(repository)
        .map(|stripped| stripped.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

fn content_hash(content: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(content);
    format!("{:x}", hasher.finalize())
}

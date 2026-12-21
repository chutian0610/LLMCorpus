use std::path::PathBuf;

use serde::Serialize;

use crate::{
    areas::list_area_documents,
    chunks::content_hash,
    disputes::{DISPUTE_OUTCOMES, DISPUTE_STATUSES, list_dispute_documents},
    extraction::SourceManifest,
    proposals::{AssertionRecord, CandidateRecord, ObjectRecord},
    reading::source_documents,
    repo::{ConfigError, other_error, relative_path},
    runtime::RuntimeStore,
    search::{SearchDocument, page_search_documents},
    wiki::{WikiPageDocument, list_wiki_documents},
};

/// Builds the search document of one Source Page.
pub fn source_search_document(manifest: &SourceManifest) -> SearchDocument {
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
    SearchDocument {
        object_id: manifest.source.source_id.clone(),
        object_type: "source_page".to_string(),
        title: manifest.source.title.clone(),
        body,
        sensitivity: manifest.source.sensitivity,
        lifecycle_status: manifest.source.lifecycle_status.clone(),
        page_id: None,
        source_id: Some(manifest.source.source_id.clone()),
        area_id: manifest.source.primary_area_id.clone(),
        topics: manifest.source.topics.clone(),
        evidence_chunk_ids: Vec::new(),
        updated_at: manifest.source.updated_at.clone(),
    }
}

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
            self.index_source(manifest)?;
            report.source_count += 1;
            for candidate in &manifest.source.candidate_assertions {
                candidates_by_id.insert(candidate.candidate_id.clone(), candidate.clone());
                report.candidate_count += 1;
            }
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
            let search_documents = page_search_documents(&document);
            self.store.upsert_search_documents(&search_documents)?;
            let mut assertion_ids = std::collections::HashSet::new();
            for assertion in &document.assertions {
                if !assertion_ids.insert(assertion.assertion_id.as_str()) {
                    return Err(other_error(format!(
                        "Wiki Page {page_id} contains duplicate Assertion ID {}",
                        assertion.assertion_id
                    )));
                }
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

                report.assertion_count += 1;
            }
        }

        self.index_area_and_dispute_pages()?;
        self.index_relationship_records()?;
        self.reconcile_proposals()?;
        report.search_document_count = self.store.search_document_count()?;
        Ok(report)
    }

    /// Indexes one Source Page and its Candidate Assertions.
    pub fn index_source(&self, manifest: &SourceManifest) -> Result<(), ConfigError> {
        self.store.save_source(&manifest.source)?;
        let path = self
            .repository
            .join("sources")
            .join(format!("{}.md", manifest.source.source_id));
        let markdown = std::fs::read_to_string(&path).map_err(other_error)?;
        self.store.save_object(&ObjectRecord {
            object_id: manifest.source.source_id.clone(),
            object_type: "source_page".to_string(),
            file_path: relative_path(&self.repository, &path),
            title: manifest.source.title.clone(),
            status: manifest.source.lifecycle_status.clone(),
            sensitivity: Some(manifest.source.sensitivity),
            updated_at: manifest.source.updated_at.clone(),
            content_hash: content_hash(markdown.as_bytes()),
        })?;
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
        }
        for candidate in &manifest.source.candidate_relationships {
            self.store.save_candidate(&CandidateRecord {
                candidate_id: candidate.candidate_relationship_id.clone(),
                kind: "relationship".to_string(),
                source_id: manifest.source.source_id.clone(),
                extraction_id: candidate.extraction_record_id.clone(),
                status: candidate.lifecycle_status.clone(),
                proposal_id: None,
                confidence: candidate.confidence,
            })?;
        }
        for hint in &manifest.source.candidate_area_hints {
            self.store.save_candidate(&CandidateRecord {
                candidate_id: hint.candidate_area_id.clone(),
                kind: "area".to_string(),
                source_id: manifest.source.source_id.clone(),
                extraction_id: hint.extraction_record_id.clone(),
                status: hint.lifecycle_status.clone(),
                proposal_id: None,
                confidence: hint.confidence,
            })?;
        }
        for hint in &manifest.source.candidate_topic_hints {
            self.store.save_candidate(&CandidateRecord {
                candidate_id: hint.candidate_topic_id.clone(),
                kind: "topic".to_string(),
                source_id: manifest.source.source_id.clone(),
                extraction_id: hint.extraction_record_id.clone(),
                status: hint.lifecycle_status.clone(),
                proposal_id: None,
                confidence: hint.confidence,
            })?;
        }
        self.store
            .upsert_search_document(&source_search_document(manifest))?;
        Ok(())
    }

    /// Indexes every Relationship Record and Dispute Page of the Knowledge Base.
    fn index_relationship_records(&self) -> Result<(), ConfigError> {
        self.store.clear_relationship_projections()?;
        for relationship in
            crate::relationships::list_relationship_documents(&self.repository)?.records
        {
            self.store.save_relationship(&relationship)?;
        }
        Ok(())
    }

    /// Rebuilds the proposal projection from the authoritative proposal records.
    ///
    /// The applied commit id stays in the index because a commit cannot contain its own id.
    fn reconcile_proposals(&self) -> Result<(), ConfigError> {
        let directory = self.repository.join("proposals");
        if !directory.exists() {
            return Ok(());
        }
        let mut paths = Vec::new();
        for entry in std::fs::read_dir(&directory).map_err(other_error)? {
            let path = entry.map_err(other_error)?.path();
            if path.extension().is_some_and(|extension| extension == "md") {
                paths.push(path);
            }
        }
        paths.sort();
        for path in paths {
            let content = std::fs::read_to_string(&path).map_err(other_error)?;
            let document = crate::proposals::parse_proposal(&content)?;
            let mut record = crate::proposals::proposal_record_from_document(&document);
            record.validation_result = document.frontmatter.validation_result.clone();
            record.validation_errors = document
                .frontmatter
                .check_results
                .iter()
                .filter(|result| *result != "passed")
                .cloned()
                .collect();
            self.store.save_proposal(&record)?;
        }
        Ok(())
    }

    fn index_area_and_dispute_pages(&self) -> Result<(), ConfigError> {
        self.store.clear_dispute_projections()?;
        let assertion_ids: std::collections::HashSet<String> = self
            .store
            .list_assertions()?
            .into_iter()
            .map(|assertion| assertion.assertion_id)
            .collect();
        for dispute in list_dispute_documents(&self.repository)? {
            if !DISPUTE_STATUSES.contains(&dispute.frontmatter.status.as_str()) {
                return Err(other_error(format!(
                    "Dispute {} has status {} outside the controlled lifecycle",
                    dispute.frontmatter.dispute_id, dispute.frontmatter.status
                )));
            }
            if let Some(resolution) = &dispute.frontmatter.resolution
                && !DISPUTE_OUTCOMES.contains(&resolution.as_str())
            {
                return Err(other_error(format!(
                    "Dispute {} has outcome {} outside the controlled vocabulary",
                    dispute.frontmatter.dispute_id, resolution
                )));
            }
            if dispute.frontmatter.citations.is_empty() {
                return Err(other_error(format!(
                    "Dispute {} requires at least one citation",
                    dispute.frontmatter.dispute_id
                )));
            }
            for side in [
                &dispute.frontmatter.side_a_assertion_id,
                &dispute.frontmatter.side_b_assertion_id,
            ] {
                if !assertion_ids.contains(side) {
                    return Err(other_error(format!(
                        "Dispute {} references unknown assertion {side}",
                        dispute.frontmatter.dispute_id
                    )));
                }
            }
            for citation in &dispute.frontmatter.citations {
                self.store
                    .validate_citations(std::slice::from_ref(citation))
                    .map_err(|error| {
                        other_error(format!(
                            "Dispute {} citation {} does not resolve: {error}",
                            dispute.frontmatter.dispute_id, citation.chunk_id
                        ))
                    })?;
            }
            let dispute_path = crate::disputes::dispute_page_path(
                &self.repository,
                &dispute.frontmatter.dispute_id,
            );
            let markdown = std::fs::read_to_string(&dispute_path).map_err(other_error)?;
            self.store.save_object(&ObjectRecord {
                object_id: dispute.frontmatter.dispute_id.clone(),
                object_type: "dispute_page".to_string(),
                file_path: relative_path(&self.repository, &dispute_path),
                title: dispute.frontmatter.title.clone(),
                status: dispute.frontmatter.status.clone(),
                sensitivity: Some(dispute.frontmatter.sensitivity),
                updated_at: dispute.frontmatter.updated_at.clone(),
                content_hash: content_hash(markdown.as_bytes()),
            })?;
            self.store
                .save_dispute(&crate::dispute_index::DisputeRecord {
                    dispute_id: dispute.frontmatter.dispute_id.clone(),
                    document: dispute.clone(),
                })?;
            self.store.upsert_search_document(&SearchDocument {
                object_id: dispute.frontmatter.dispute_id.clone(),
                object_type: "dispute_page".to_string(),
                title: dispute.frontmatter.title.clone(),
                body: format!(
                    "{}\n{}\n{}\n{}",
                    dispute.conflict, dispute.evidence, dispute.temporal_scope, dispute.resolution
                ),
                sensitivity: dispute.frontmatter.sensitivity,
                lifecycle_status: dispute.frontmatter.status.clone(),
                page_id: None,
                source_id: None,
                area_id: None,
                topics: Vec::new(),
                evidence_chunk_ids: dispute
                    .frontmatter
                    .citations
                    .iter()
                    .map(|citation| citation.chunk_id.clone())
                    .collect(),
                updated_at: dispute.frontmatter.updated_at.clone(),
            })?;
        }
        for area in list_area_documents(&self.repository)? {
            let area_path =
                crate::areas::area_page_path(&self.repository, &area.frontmatter.area_id);
            let markdown = std::fs::read_to_string(&area_path).map_err(other_error)?;
            self.store.save_object(&ObjectRecord {
                object_id: area.frontmatter.area_id.clone(),
                object_type: "area_page".to_string(),
                file_path: relative_path(&self.repository, &area_path),
                title: area.frontmatter.title.clone(),
                status: area.frontmatter.status.clone(),
                sensitivity: Some(area.frontmatter.sensitivity),
                updated_at: area.frontmatter.updated_at.clone(),
                content_hash: content_hash(markdown.as_bytes()),
            })?;
            self.store.upsert_search_document(&SearchDocument {
                object_id: area.frontmatter.area_id.clone(),
                object_type: "area_page".to_string(),
                title: area.frontmatter.title.clone(),
                body: format!("{}\n{}", area.purpose, area.inclusion_criteria),
                sensitivity: area.frontmatter.sensitivity,
                lifecycle_status: area.frontmatter.status.clone(),
                page_id: None,
                source_id: None,
                area_id: Some(area.frontmatter.area_id.clone()),
                topics: Vec::new(),
                evidence_chunk_ids: Vec::new(),
                updated_at: area.frontmatter.updated_at.clone(),
            })?;
        }
        Ok(())
    }

    fn wiki_documents(&self) -> Result<Vec<WikiPageDocument>, ConfigError> {
        list_wiki_documents(&self.repository)
    }
}

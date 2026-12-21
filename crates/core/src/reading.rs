use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::{
    areas::{area_view, list_area_documents},
    chunks::ChunkRecord,
    config::Sensitivity,
    extraction::{SourceManifest, parse_source_manifest},
    repo::{ConfigError, other_error, relative_path},
    runtime::RuntimeStore,
    wiki::{WikiPageDocument, list_wiki_documents, parse_wiki_page},
};

#[derive(Debug, Clone, Serialize)]
pub struct RawManifestSummary {
    pub raw_id: String,
    pub original_filename: String,
    pub content_sha256: String,
    pub size_bytes: u64,
    pub captured_at: String,
    pub lifecycle: String,
    pub storage_key: String,
    pub manifest_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CitationAnchor {
    pub chunk_id: String,
    pub chunk_set_id: Option<String>,
    pub content_sha256: Option<String>,
    pub resolves: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChunkLineage {
    pub chunk_id: String,
    pub chunk_set_id: String,
    pub ordinal: u32,
    pub heading_path: Vec<String>,
    pub content_sha256: String,
    pub text: String,
    pub readable_raw: Option<RawManifestSummary>,
    pub original_raw: Option<RawManifestSummary>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssertionView {
    pub assertion_id: String,
    pub page_id: String,
    pub candidate_id: Option<String>,
    pub label: String,
    pub text: String,
    pub status: String,
    pub sensitivity: Sensitivity,
    pub confidence: Option<f64>,
    pub classification: Option<String>,
    pub source_id: Option<String>,
    pub citations: Vec<CitationAnchor>,
    pub lineage: Vec<ChunkLineage>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageView {
    pub page_id: String,
    pub title: String,
    pub status: String,
    pub sensitivity: Sensitivity,
    pub summary: String,
    pub topics: Vec<String>,
    pub primary_area: Option<String>,
    pub file_path: String,
    pub markdown: String,
    pub assertions: Vec<AssertionView>,
    pub sources: Vec<SourceLink>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceLink {
    pub source_id: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceView {
    pub source_id: String,
    pub title: String,
    pub status: String,
    pub sensitivity: Sensitivity,
    pub summary: String,
    pub key_points: Vec<String>,
    pub structure: String,
    pub original_raw_id: String,
    pub readable_raw_id: String,
    pub chunk_set_id: String,
    pub extraction_record_id: String,
    pub file_path: String,
    pub markdown: String,
    pub candidate_assertions: Vec<CandidateAssertionView>,
    pub candidate_relationships: Vec<CandidateRelationshipView>,
    pub candidate_area_hints: Vec<CandidateAreaSummary>,
    pub candidate_topic_hints: Vec<CandidateTopicSummary>,
    pub primary_area_id: Option<String>,
    pub topics: Vec<String>,
    pub related_pages: Vec<SourceLink>,
    pub chunks: Vec<ChunkSummary>,
    pub updated_at: String,
}

/// One model-proposed Area hint with its Source lineage.
#[derive(Debug, Clone, Serialize)]
pub struct CandidateAreaSummary {
    pub candidate_area_id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub confidence: f64,
    pub inclusion_criteria: String,
    pub lifecycle_status: String,
    pub promoted_area_id: Option<String>,
    pub citations: Vec<CitationAnchor>,
    pub source_id: String,
    pub extraction_record_id: String,
}

/// One model-proposed Topic hint with its Source lineage.
#[derive(Debug, Clone, Serialize)]
pub struct CandidateTopicSummary {
    pub candidate_topic_id: String,
    pub title: String,
    pub confidence: f64,
    pub lifecycle_status: String,
    pub citations: Vec<CitationAnchor>,
    pub source_id: String,
    pub extraction_record_id: String,
}

/// The strict separation used by Area browsing: confirmed records and model hints.
#[derive(Debug, Clone, Serialize)]
pub struct AreaCatalog {
    pub areas: Vec<crate::areas::AreaView>,
    pub candidate_areas: Vec<CandidateAreaSummary>,
    pub candidate_topics: Vec<CandidateTopicSummary>,
}

/// One side of a governed Dispute, linked back to its canonical Assertion view.
#[derive(Debug, Clone, Serialize)]
pub struct DisputeAssertionView {
    pub assertion_id: String,
    pub page_id: String,
    pub label: String,
    pub text: String,
    pub status: String,
    pub citations: Vec<CitationAnchor>,
}

/// A complete read view of one Git-authoritative Dispute Page.
#[derive(Debug, Clone, Serialize)]
pub struct DisputeView {
    pub dispute_id: String,
    pub title: String,
    pub status: String,
    pub sensitivity: Sensitivity,
    pub side_a: DisputeAssertionView,
    pub side_b: DisputeAssertionView,
    pub resolution: Option<String>,
    pub selected_assertion_id: Option<String>,
    pub citations: Vec<CitationAnchor>,
    pub conflict: String,
    pub evidence: String,
    pub temporal_scope: String,
    pub resolution_note: String,
    pub history: Vec<String>,
    pub file_path: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateAssertionView {
    pub candidate_id: String,
    pub text: String,
    pub confidence: f64,
    pub classification: String,
    pub lifecycle_status: String,
    pub promoted_assertion_id: Option<String>,
    pub citations: Vec<CitationAnchor>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateRelationshipView {
    pub candidate_relationship_id: String,
    pub from_page_id: Option<String>,
    pub to_page_id: Option<String>,
    pub from_page_title: String,
    pub to_page_title: String,
    pub relation_type: String,
    pub confidence: f64,
    pub citations: Vec<CitationAnchor>,
}

/// One Candidate Relationship with its Source lineage.
#[derive(Debug, Clone, Serialize)]
pub struct CandidateRelationshipSummary {
    pub candidate_relationship_id: String,
    /// The Stable ID of the first endpoint, a Wiki Page or a Source.
    pub from_page_id: Option<String>,
    /// The Stable ID of the second endpoint, a Wiki Page or a Source.
    pub to_page_id: Option<String>,
    pub from_page_title: String,
    pub to_page_title: String,
    pub relation_type: String,
    pub confidence: f64,
    pub lifecycle_status: String,
    pub promoted_relationship_id: Option<String>,
    pub citations: Vec<CitationAnchor>,
    pub source_id: String,
    pub extraction_record_id: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChunkSummary {
    pub chunk_id: String,
    pub ordinal: u32,
    pub heading_path: Vec<String>,
    pub content_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChunkView {
    pub chunk_id: String,
    pub chunk_set_id: String,
    pub original_raw_id: String,
    pub readable_raw_id: String,
    pub ordinal: u32,
    pub heading_path: Vec<String>,
    pub byte_start: u64,
    pub byte_end: u64,
    pub content_sha256: String,
    pub text: String,
    pub lineage: Option<ChunkLineage>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObjectView {
    pub object_id: String,
    pub object_type: String,
    pub title: String,
    pub status: String,
    pub sensitivity: Option<Sensitivity>,
    pub file_path: String,
    pub updated_at: String,
    pub content_hash: String,
    pub page: Option<PageView>,
    pub source: Option<SourceView>,
    pub assertion: Option<AssertionView>,
    pub chunk: Option<ChunkView>,
}

#[derive(Clone)]
pub struct ReadingService {
    repository: PathBuf,
    store: RuntimeStore,
}

impl ReadingService {
    pub fn new(repository: impl Into<PathBuf>, store: RuntimeStore) -> Self {
        Self {
            repository: repository.into(),
            store,
        }
    }

    /// Reads one Canonical Wiki Page and the assertions it holds.
    pub fn page(&self, page_id: &str) -> Result<Option<PageView>, ConfigError> {
        let path = self.repository.join("wiki").join(format!("{page_id}.md"));
        let Some(markdown) = read_optional(&path)? else {
            return Ok(None);
        };
        let document = parse_wiki_page(&markdown)?;
        let mut assertions = Vec::new();
        for block in &document.assertions {
            assertions.push(self.assertion_view(block, &document)?);
        }
        Ok(Some(PageView {
            page_id: document.frontmatter.page_id.clone(),
            title: document.frontmatter.title.clone(),
            status: document.frontmatter.status.clone(),
            sensitivity: document.frontmatter.sensitivity,
            summary: document.summary.clone(),
            topics: document.frontmatter.topics.clone(),
            primary_area: document.frontmatter.primary_area.clone(),
            file_path: relative_path(&self.repository, &path),
            markdown,
            assertions,
            sources: document
                .sources
                .iter()
                .map(|source| SourceLink {
                    source_id: source.source_id.clone(),
                    title: source.title.clone(),
                })
                .collect(),
            updated_at: document.frontmatter.updated_at.clone(),
        }))
    }

    /// Reads one Assertion with its Citation Anchors and reverse lineage.
    pub fn assertion(&self, assertion_id: &str) -> Result<Option<AssertionView>, ConfigError> {
        for document in self.pages()? {
            if let Some(block) = document.find_assertion(assertion_id) {
                return Ok(Some(self.assertion_view(block, &document)?));
            }
        }
        Ok(None)
    }

    /// Reads one Chunk with its lineage through the Readable Raw to the Original Raw.
    pub fn chunk(&self, chunk_id: &str) -> Result<Option<ChunkView>, ConfigError> {
        let Some(chunk) = self.store.get_chunk(chunk_id)? else {
            return Ok(None);
        };
        let lineage = self.chunk_lineage(&chunk)?;
        Ok(Some(ChunkView {
            chunk_id: chunk.chunk_id.clone(),
            chunk_set_id: chunk.chunk_set_id.clone(),
            original_raw_id: chunk.original_raw_id.clone(),
            readable_raw_id: chunk.readable_raw_id.clone(),
            ordinal: chunk.ordinal,
            heading_path: chunk.heading_path.clone(),
            byte_start: chunk.byte_start,
            byte_end: chunk.byte_end,
            content_sha256: chunk.content_sha256.clone(),
            text: chunk.text.clone(),
            lineage,
        }))
    }

    /// Reads confirmed Areas and Candidate Area/Topic hints in separate collections.
    pub fn areas(&self) -> Result<AreaCatalog, ConfigError> {
        let mut areas = Vec::new();
        for document in list_area_documents(&self.repository)? {
            areas.push(area_view(&document, &self.repository)?);
        }
        let mut candidate_areas = Vec::new();
        let mut candidate_topics = Vec::new();
        for manifest in source_documents(&self.repository)? {
            for hint in &manifest.source.candidate_area_hints {
                candidate_areas.push(self.candidate_area_summary(hint, &manifest.source.source_id));
            }
            for hint in &manifest.source.candidate_topic_hints {
                candidate_topics
                    .push(self.candidate_topic_summary(hint, &manifest.source.source_id));
            }
        }
        Ok(AreaCatalog {
            areas,
            candidate_areas,
            candidate_topics,
        })
    }

    /// Reads one human-confirmed Area Page.
    pub fn area(&self, area_id: &str) -> Result<Option<crate::areas::AreaView>, ConfigError> {
        for document in list_area_documents(&self.repository)? {
            if document.frontmatter.area_id == area_id {
                return Ok(Some(area_view(&document, &self.repository)?));
            }
        }
        Ok(None)
    }

    fn candidate_area_summary(
        &self,
        hint: &crate::extraction::CandidateAreaHint,
        source_id: &str,
    ) -> CandidateAreaSummary {
        CandidateAreaSummary {
            candidate_area_id: hint.candidate_area_id.clone(),
            title: hint.title.clone(),
            aliases: hint.aliases.clone(),
            confidence: hint.confidence,
            inclusion_criteria: hint.inclusion_criteria.clone(),
            lifecycle_status: hint.lifecycle_status.clone(),
            promoted_area_id: hint.promoted_area_id.clone(),
            citations: hint
                .citations
                .iter()
                .map(|citation| self.citation_anchor(&citation.chunk_id))
                .collect(),
            source_id: source_id.to_string(),
            extraction_record_id: hint.extraction_record_id.clone(),
        }
    }

    fn candidate_topic_summary(
        &self,
        hint: &crate::extraction::CandidateTopicHint,
        source_id: &str,
    ) -> CandidateTopicSummary {
        CandidateTopicSummary {
            candidate_topic_id: hint.candidate_topic_id.clone(),
            title: hint.title.clone(),
            confidence: hint.confidence,
            lifecycle_status: hint.lifecycle_status.clone(),
            citations: hint
                .citations
                .iter()
                .map(|citation| self.citation_anchor(&citation.chunk_id))
                .collect(),
            source_id: source_id.to_string(),
            extraction_record_id: hint.extraction_record_id.clone(),
        }
    }

    /// Reads one Source Page with its candidates and chunks.
    pub fn source(&self, source_id: &str) -> Result<Option<SourceView>, ConfigError> {
        let path = self
            .repository
            .join("sources")
            .join(format!("{source_id}.md"));
        let Some(markdown) = read_optional(&path)? else {
            return Ok(None);
        };
        let manifest = parse_source_manifest(&markdown)?;
        let source = &manifest.source;
        let mut candidate_assertions = Vec::new();
        for candidate in &source.candidate_assertions {
            candidate_assertions.push(CandidateAssertionView {
                candidate_id: candidate.candidate_id.clone(),
                text: candidate.text.clone(),
                confidence: candidate.confidence,
                classification: candidate.classification.clone(),
                lifecycle_status: candidate.lifecycle_status.clone(),
                promoted_assertion_id: candidate.promoted_assertion_id.clone(),
                citations: candidate
                    .citations
                    .iter()
                    .map(|citation| self.citation_anchor(&citation.chunk_id))
                    .collect(),
            });
        }
        let candidate_relationships = source
            .candidate_relationships
            .iter()
            .map(|candidate| CandidateRelationshipView {
                candidate_relationship_id: candidate.candidate_relationship_id.clone(),
                from_page_id: candidate.from_page_id.clone(),
                to_page_id: candidate.to_page_id.clone(),
                from_page_title: candidate.from_page_title.clone(),
                to_page_title: candidate.to_page_title.clone(),
                relation_type: candidate.relation_type.clone(),
                confidence: candidate.confidence,
                citations: candidate
                    .citations
                    .iter()
                    .map(|citation| self.citation_anchor(&citation.chunk_id))
                    .collect(),
            })
            .collect();
        let chunks = self
            .store
            .chunks_for_set(&source.chunk_set_id)?
            .into_iter()
            .map(|chunk| ChunkSummary {
                chunk_id: chunk.chunk_id,
                ordinal: chunk.ordinal,
                heading_path: chunk.heading_path,
                content_sha256: chunk.content_sha256,
            })
            .collect();
        Ok(Some(SourceView {
            source_id: source.source_id.clone(),
            title: source.title.clone(),
            status: source.lifecycle_status.clone(),
            sensitivity: self
                .store
                .get_object(&source.source_id)
                .ok()
                .flatten()
                .and_then(|object| object.sensitivity)
                .unwrap_or(Sensitivity::LocalOnly),
            summary: source.summary.clone(),
            key_points: source.key_points.clone(),
            structure: source.structure.clone(),
            original_raw_id: source.original_raw_id.clone(),
            readable_raw_id: source.readable_raw_id.clone(),
            chunk_set_id: source.chunk_set_id.clone(),
            extraction_record_id: source.extraction_record_id.clone(),
            file_path: relative_path(&self.repository, &path),
            markdown,
            candidate_assertions,
            candidate_relationships,
            candidate_area_hints: source
                .candidate_area_hints
                .iter()
                .map(|hint| self.candidate_area_summary(hint, &source.source_id))
                .collect(),
            candidate_topic_hints: source
                .candidate_topic_hints
                .iter()
                .map(|hint| self.candidate_topic_summary(hint, &source.source_id))
                .collect(),
            primary_area_id: source.primary_area_id.clone(),
            topics: source.topics.clone(),
            related_pages: Vec::new(),
            chunks,
            updated_at: source.updated_at.clone(),
        }))
    }

    /// Lists every Candidate Relationship of the corpus with its Source lineage.
    pub fn candidate_relationships(
        &self,
    ) -> Result<Vec<CandidateRelationshipSummary>, ConfigError> {
        let mut summaries = Vec::new();
        for manifest in source_documents(&self.repository)? {
            for candidate in &manifest.source.candidate_relationships {
                summaries.push(CandidateRelationshipSummary {
                    candidate_relationship_id: candidate.candidate_relationship_id.clone(),
                    from_page_id: candidate.from_page_id.clone(),
                    to_page_id: candidate.to_page_id.clone(),
                    from_page_title: candidate.from_page_title.clone(),
                    to_page_title: candidate.to_page_title.clone(),
                    relation_type: candidate.relation_type.clone(),
                    confidence: candidate.confidence,
                    lifecycle_status: candidate.lifecycle_status.clone(),
                    promoted_relationship_id: candidate.promoted_relationship_id.clone(),
                    citations: candidate
                        .citations
                        .iter()
                        .map(|citation| self.citation_anchor(&citation.chunk_id))
                        .collect(),
                    source_id: manifest.source.source_id.clone(),
                    extraction_record_id: manifest.source.extraction_record_id.clone(),
                });
            }
        }
        Ok(summaries)
    }

    /// Lists complete dispute views, optionally narrowed by controlled status.
    pub fn disputes(&self, status: Option<&str>) -> Result<Vec<DisputeView>, ConfigError> {
        let mut views = self
            .dispute_documents()?
            .into_iter()
            .map(|document| self.dispute_view(&document))
            .collect::<Result<Vec<_>, _>>()?;
        views.sort_by(|left, right| left.dispute_id.cmp(&right.dispute_id));
        if let Some(status) = status {
            views.retain(|view| view.status == status);
        }
        Ok(views)
    }

    /// Reads one complete dispute with both canonical Assertion views.
    pub fn dispute(&self, dispute_id: &str) -> Result<Option<DisputeView>, ConfigError> {
        match self
            .dispute_documents()?
            .into_iter()
            .find(|document| document.frontmatter.dispute_id == dispute_id)
        {
            Some(document) => Ok(Some(self.dispute_view(&document)?)),
            None => Ok(None),
        }
    }

    /// Reads one governed object and dispatches to the matching read view.
    pub fn object(&self, object_id: &str) -> Result<Option<ObjectView>, ConfigError> {
        let projection = self.store.get_object(object_id)?;
        let object_type = projection
            .as_ref()
            .map(|object| object.object_type.clone())
            .unwrap_or_else(|| object_type_from_id(object_id));
        let view = match object_type.as_str() {
            "wiki_page" => self.page(object_id)?.map(|page| ObjectView {
                object_id: object_id.to_string(),
                object_type: object_type.clone(),
                title: page.title.clone(),
                status: page.status.clone(),
                sensitivity: Some(page.sensitivity),
                file_path: page.file_path.clone(),
                updated_at: page.updated_at.clone(),
                content_hash: String::new(),
                page: Some(page),
                source: None,
                assertion: None,
                chunk: None,
            }),
            "source_page" => self.source(object_id)?.map(|source| ObjectView {
                object_id: object_id.to_string(),
                object_type: object_type.clone(),
                title: source.title.clone(),
                status: source.status.clone(),
                sensitivity: Some(source.sensitivity),
                file_path: source.file_path.clone(),
                updated_at: source.updated_at.clone(),
                content_hash: String::new(),
                page: None,
                source: Some(source),
                assertion: None,
                chunk: None,
            }),
            "assertion" => self.assertion(object_id)?.map(|assertion| ObjectView {
                object_id: object_id.to_string(),
                object_type: object_type.clone(),
                title: assertion.label.clone(),
                status: assertion.status.clone(),
                sensitivity: Some(assertion.sensitivity),
                file_path: String::new(),
                updated_at: assertion.updated_at.clone(),
                content_hash: String::new(),
                page: None,
                source: None,
                assertion: Some(assertion),
                chunk: None,
            }),
            "chunk" => self.chunk(object_id)?.map(|chunk| ObjectView {
                object_id: object_id.to_string(),
                object_type: object_type.clone(),
                title: chunk.chunk_id.clone(),
                status: "active".to_string(),
                sensitivity: None,
                file_path: String::new(),
                updated_at: String::new(),
                content_hash: chunk.content_sha256.clone(),
                page: None,
                source: None,
                assertion: None,
                chunk: Some(chunk),
            }),
            _ => None,
        };
        Ok(view.or_else(|| {
            projection.map(|object| ObjectView {
                object_id: object.object_id,
                object_type: object.object_type,
                title: object.title,
                status: object.status,
                sensitivity: object.sensitivity,
                file_path: object.file_path,
                updated_at: object.updated_at,
                content_hash: object.content_hash,
                page: None,
                source: None,
                assertion: None,
                chunk: None,
            })
        }))
    }

    fn assertion_view(
        &self,
        block: &crate::wiki::AssertionBlock,
        document: &WikiPageDocument,
    ) -> Result<AssertionView, ConfigError> {
        let record = self.store.get_assertion(&block.assertion_id)?;
        let citations = block
            .evidence_chunk_ids
            .iter()
            .map(|chunk_id| self.citation_anchor(chunk_id))
            .collect();
        let mut lineage = Vec::new();
        for chunk_id in &block.evidence_chunk_ids {
            if let Some(chunk) = self.store.get_chunk(chunk_id)?
                && let Some(chunk_lineage) = self.chunk_lineage(&chunk)?
            {
                lineage.push(chunk_lineage);
            }
        }
        Ok(AssertionView {
            assertion_id: block.assertion_id.clone(),
            page_id: document.frontmatter.page_id.clone(),
            candidate_id: block.candidate_id.clone(),
            label: block.label.clone(),
            text: block.text.clone(),
            status: block.status.clone(),
            sensitivity: document.frontmatter.sensitivity,
            confidence: record.as_ref().and_then(|record| record.confidence),
            classification: record
                .as_ref()
                .and_then(|record| record.classification.clone()),
            source_id: block.source_id.clone(),
            citations,
            lineage,
            updated_at: document.frontmatter.updated_at.clone(),
        })
    }

    fn citation_anchor(&self, chunk_id: &str) -> CitationAnchor {
        match self.store.get_chunk(chunk_id) {
            Ok(Some(chunk)) => CitationAnchor {
                chunk_id: chunk_id.to_string(),
                chunk_set_id: Some(chunk.chunk_set_id),
                content_sha256: Some(chunk.content_sha256),
                resolves: true,
            },
            _ => CitationAnchor {
                chunk_id: chunk_id.to_string(),
                chunk_set_id: None,
                content_sha256: None,
                resolves: false,
            },
        }
    }

    fn chunk_lineage(&self, chunk: &ChunkRecord) -> Result<Option<ChunkLineage>, ConfigError> {
        let readable_raw = self.raw_summary(&chunk.readable_raw_id)?;
        let original_raw = self.raw_summary(&chunk.original_raw_id)?;
        Ok(Some(ChunkLineage {
            chunk_id: chunk.chunk_id.clone(),
            chunk_set_id: chunk.chunk_set_id.clone(),
            ordinal: chunk.ordinal,
            heading_path: chunk.heading_path.clone(),
            content_sha256: chunk.content_sha256.clone(),
            text: chunk.text.clone(),
            readable_raw,
            original_raw,
        }))
    }

    fn raw_summary(&self, raw_id: &str) -> Result<Option<RawManifestSummary>, ConfigError> {
        let Some(raw) = self.store.get_raw(raw_id)? else {
            return Ok(None);
        };
        Ok(Some(RawManifestSummary {
            raw_id: raw.raw_id.clone(),
            original_filename: raw.original_filename.clone(),
            content_sha256: raw.content_sha256.clone(),
            size_bytes: raw.size_bytes,
            captured_at: raw.captured_at.clone(),
            lifecycle: raw.lifecycle.clone(),
            storage_key: raw.storage_key.clone(),
            manifest_path: format!("raw/{}.yaml", raw.raw_id),
        }))
    }

    fn pages(&self) -> Result<Vec<WikiPageDocument>, ConfigError> {
        list_wiki_documents(&self.repository)
    }

    fn dispute_documents(&self) -> Result<Vec<crate::disputes::DisputePageDocument>, ConfigError> {
        crate::disputes::list_dispute_documents(&self.repository)
    }

    fn dispute_assertion(&self, assertion_id: &str) -> Result<DisputeAssertionView, ConfigError> {
        for page in self.pages()? {
            let Some(block) = page.find_assertion(assertion_id) else {
                continue;
            };
            return Ok(DisputeAssertionView {
                assertion_id: block.assertion_id.clone(),
                page_id: page.frontmatter.page_id.clone(),
                label: block.label.clone(),
                text: block.text.clone(),
                status: block.status.clone(),
                citations: block
                    .evidence_chunk_ids
                    .iter()
                    .map(|chunk_id| self.citation_anchor(chunk_id))
                    .collect(),
            });
        }
        Err(crate::repo::other_error(format!(
            "dispute assertion {assertion_id} does not exist"
        )))
    }

    fn dispute_view(
        &self,
        document: &crate::disputes::DisputePageDocument,
    ) -> Result<DisputeView, ConfigError> {
        let side_a = self.dispute_assertion(&document.frontmatter.side_a_assertion_id)?;
        let side_b = self.dispute_assertion(&document.frontmatter.side_b_assertion_id)?;
        let path =
            crate::disputes::dispute_page_path(&self.repository, &document.frontmatter.dispute_id);
        Ok(DisputeView {
            dispute_id: document.frontmatter.dispute_id.clone(),
            title: document.frontmatter.title.clone(),
            status: document.frontmatter.status.clone(),
            sensitivity: document.frontmatter.sensitivity,
            side_a,
            side_b,
            resolution: document.frontmatter.resolution.clone(),
            selected_assertion_id: document.frontmatter.selected_assertion_id.clone(),
            citations: document
                .frontmatter
                .citations
                .iter()
                .map(|citation| self.citation_anchor(&citation.chunk_id))
                .collect(),
            conflict: document.conflict.clone(),
            evidence: document.evidence.clone(),
            temporal_scope: document.temporal_scope.clone(),
            resolution_note: document.resolution.clone(),
            history: document.history.clone(),
            file_path: relative_path(&self.repository, &path),
            created_at: document.frontmatter.created_at.clone(),
            updated_at: document.frontmatter.updated_at.clone(),
        })
    }
}

pub fn object_type_from_id(object_id: &str) -> String {
    for (prefix, object_type) in [
        ("page_", "wiki_page"),
        ("src_", "source_page"),
        ("as_", "assertion"),
        ("chunk_", "chunk"),
        ("raw_", "raw"),
        ("cad_", "candidate_assertion"),
        ("crel_", "candidate_relationship"),
        ("proposal_", "change_proposal"),
        ("rel_", "relationship"),
        ("area_", "area_page"),
        ("disp_", "dispute_page"),
    ] {
        if object_id.starts_with(prefix) {
            return object_type.to_string();
        }
    }
    "object".to_string()
}

pub fn source_documents(repository: &Path) -> Result<Vec<SourceManifest>, ConfigError> {
    let directory = repository.join("sources");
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
        documents.push(parse_source_manifest(&content)?);
    }
    Ok(documents)
}

fn read_optional(path: &Path) -> Result<Option<String>, ConfigError> {
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(std::fs::read_to_string(path).map_err(other_error)?))
}

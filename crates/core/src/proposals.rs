use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::Utc;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    chunks::CitationReference,
    config::{Config, Sensitivity},
    extraction::{CandidateAssertion, SourceManifest, parse_source_manifest, render_source_page},
    git,
    ids::StableId,
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
    wiki::{
        AssertionBlock, WikiPageDocument, assertion_label, parse_wiki_page, render_wiki_page,
        wiki_page_path,
    },
};

pub const PROPOSAL_ID_PREFIX: &str = "proposal_";
pub const ASSERTION_ID_PREFIX: &str = "as_";
pub const PAGE_ID_PREFIX: &str = "page_";
pub const PROMOTABLE_CANDIDATE_STATUSES: [&str; 3] = ["new", "validated", "proposed"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalKind {
    CandidateAssertionPromotion,
    CandidateRelationshipPromotion,
    CandidateAreaPromotion,
    HumanEdit,
    FeedbackCandidate,
    LifecycleChange,
}

impl ProposalKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProposalKind::CandidateAssertionPromotion => "candidate_assertion_promotion",
            ProposalKind::CandidateRelationshipPromotion => "candidate_relationship_promotion",
            ProposalKind::CandidateAreaPromotion => "candidate_area_promotion",
            ProposalKind::HumanEdit => "human_edit",
            ProposalKind::FeedbackCandidate => "feedback_candidate",
            ProposalKind::LifecycleChange => "lifecycle_change",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "candidate_assertion_promotion" => Some(ProposalKind::CandidateAssertionPromotion),
            "candidate_relationship_promotion" => {
                Some(ProposalKind::CandidateRelationshipPromotion)
            }
            "candidate_area_promotion" => Some(ProposalKind::CandidateAreaPromotion),
            "human_edit" => Some(ProposalKind::HumanEdit),
            "feedback_candidate" => Some(ProposalKind::FeedbackCandidate),
            "lifecycle_change" => Some(ProposalKind::LifecycleChange),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Drafted,
    Proposed,
    Applied,
    Rejected,
    Failed,
}

impl ProposalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProposalStatus::Drafted => "drafted",
            ProposalStatus::Proposed => "proposed",
            ProposalStatus::Applied => "applied",
            ProposalStatus::Rejected => "rejected",
            ProposalStatus::Failed => "failed",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "drafted" => Some(ProposalStatus::Drafted),
            "proposed" => Some(ProposalStatus::Proposed),
            "applied" => Some(ProposalStatus::Applied),
            "rejected" => Some(ProposalStatus::Rejected),
            "failed" => Some(ProposalStatus::Failed),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalTarget {
    pub page_id: String,
    pub page_title: String,
    pub new_page: bool,
    pub page_before_sha256: Option<String>,
    pub source_id: Option<String>,
    pub source_before_sha256: Option<String>,
    pub assertion_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalApplication {
    pub result: String,
    pub actor: String,
    pub at: String,
    pub base_commit: Option<String>,
    pub commit_subject: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalFrontmatter {
    pub proposal_id: String,
    pub title: String,
    pub kind: ProposalKind,
    pub status: ProposalStatus,
    pub created_from: String,
    pub extraction_id: Option<String>,
    pub candidate_id: Option<String>,
    pub source_id: Option<String>,
    pub target: ProposalTarget,
    pub affected_ids: Vec<String>,
    pub evidence_chunk_ids: Vec<String>,
    pub sensitivity: Sensitivity,
    pub base_commit: Option<String>,
    pub validation_hash: Option<String>,
    pub application: Option<ProposalApplication>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalDocument {
    pub frontmatter: ProposalFrontmatter,
    pub reason: String,
    pub evidence: String,
    pub before: String,
    pub after: String,
    pub validation: String,
    pub application: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProposalView {
    pub proposal_id: String,
    pub title: String,
    pub kind: ProposalKind,
    pub status: ProposalStatus,
    pub created_from: String,
    pub candidate_id: Option<String>,
    pub source_id: Option<String>,
    pub extraction_id: Option<String>,
    pub target: ProposalTarget,
    pub affected_ids: Vec<String>,
    pub evidence_chunk_ids: Vec<String>,
    pub sensitivity: Sensitivity,
    pub base_commit: Option<String>,
    pub validation_hash: Option<String>,
    pub validation_result: Option<String>,
    pub validation_errors: Vec<String>,
    pub application: Option<ProposalApplication>,
    pub application_commit: Option<String>,
    pub reason: String,
    pub evidence: String,
    pub before: String,
    pub after: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct CandidatePromotionRequest {
    pub candidate_id: String,
    pub target_page_id: Option<String>,
    pub new_page_title: Option<String>,
    pub reason: Option<String>,
    pub actor: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProposalApplicationOutcome {
    pub proposal_id: String,
    pub result: String,
    pub status: ProposalStatus,
    pub commit: Option<String>,
    pub assertion_id: Option<String>,
    pub page_id: Option<String>,
    pub candidate_id: Option<String>,
    pub validation_hash: Option<String>,
    pub errors: Vec<String>,
    pub message: String,
}

#[derive(Debug, Error)]
pub enum ProposalError {
    #[error("proposal {proposal_id} does not exist")]
    NotFound { proposal_id: String },
    #[error("proposal {proposal_id} cannot be approved: {reason}")]
    Invalid {
        proposal_id: String,
        reason: String,
        details: Vec<String>,
    },
    #[error(transparent)]
    Config(#[from] ConfigError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyFault {
    AfterCommitBeforeIndex,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProposalRecord {
    pub proposal_id: String,
    pub kind: String,
    pub status: String,
    pub title: String,
    pub candidate_id: Option<String>,
    pub source_id: Option<String>,
    pub target_page_id: Option<String>,
    pub assertion_id: Option<String>,
    pub affected_ids: Vec<String>,
    pub evidence_chunk_ids: Vec<String>,
    pub validation_hash: Option<String>,
    pub validation_result: Option<String>,
    pub validation_errors: Vec<String>,
    pub application_result: Option<String>,
    pub application_commit: Option<String>,
    pub application_actor: Option<String>,
    pub application_at: Option<String>,
    pub application_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AssertionRecord {
    pub assertion_id: String,
    pub page_id: String,
    pub candidate_id: Option<String>,
    pub source_id: Option<String>,
    pub label: String,
    pub text: String,
    pub status: String,
    pub confidence: Option<f64>,
    pub classification: Option<String>,
    pub evidence_chunk_ids: Vec<String>,
    pub citations: Vec<CitationReference>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WikiPageRecord {
    pub page_id: String,
    pub title: String,
    pub language: String,
    pub primary_area: Option<String>,
    pub topics: Vec<String>,
    pub sensitivity: String,
    pub status: String,
    pub assertion_count: usize,
    pub content_sha256: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateRecord {
    pub candidate_id: String,
    pub kind: String,
    pub source_id: String,
    pub extraction_id: String,
    pub status: String,
    pub proposal_id: Option<String>,
    pub confidence: f64,
}

pub struct ProposalService {
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
    apply_lock: Arc<tokio::sync::Mutex<()>>,
    fault: Option<ApplyFault>,
}

impl ProposalService {
    pub fn new(repository: impl Into<PathBuf>, config: Config, store: RuntimeStore) -> Self {
        Self {
            repository: repository.into(),
            config,
            store,
            apply_lock: Arc::new(tokio::sync::Mutex::new(())),
            fault: None,
        }
    }

    pub fn with_apply_fault(mut self, fault: ApplyFault) -> Self {
        self.fault = Some(fault);
        self
    }

    /// Lists proposals, optionally narrowed by status and kind.
    pub fn list(
        &self,
        status: Option<ProposalStatus>,
        kind: Option<ProposalKind>,
    ) -> Result<Vec<ProposalView>, ProposalError> {
        let mut views = Vec::new();
        for document in self.list_documents()? {
            let view = self.view_of(&document)?;
            if status.is_some_and(|status| status != view.status) {
                continue;
            }
            if kind.is_some_and(|kind| kind != view.kind) {
                continue;
            }
            views.push(view);
        }
        Ok(views)
    }

    /// Reads one proposal with its lineage, validation result, and application outcome.
    pub fn get(&self, proposal_id: &str) -> Result<Option<ProposalView>, ProposalError> {
        let Some(document) = self.read_document(proposal_id).map_err(|error| {
            ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: "the proposal frontmatter is invalid".to_string(),
                details: vec![error.to_string()],
            }
        })? else {
            return Ok(None);
        };
        Ok(Some(self.view_of(&document)?))
    }

    /// Drafts one promotion proposal for exactly one Candidate Assertion.
    pub fn create_candidate_promotion(
        &self,
        request: CandidatePromotionRequest,
    ) -> Result<ProposalView, ProposalError> {
        let proposal_id = StableId::generate(PROPOSAL_ID_PREFIX)?
            .as_str()
            .to_string();
        let source = self
            .find_source_with_candidate(&request.candidate_id)?
            .ok_or_else(|| ProposalError::NotFound {
                proposal_id: request.candidate_id.clone(),
            })?;
        let candidate = source
            .source
            .candidate_assertions
            .iter()
            .find(|candidate| candidate.candidate_id == request.candidate_id)
            .cloned()
            .ok_or_else(|| ProposalError::NotFound {
                proposal_id: request.candidate_id.clone(),
            })?;
        if candidate.lifecycle_status == "suspected_duplicate" {
            return Err(ProposalError::Invalid {
                proposal_id: request.candidate_id.clone(),
                reason: "the candidate is marked suspected_duplicate and must be resolved first"
                    .to_string(),
                details: Vec::new(),
            });
        }
        if candidate.lifecycle_status == "accepted" {
            return Err(ProposalError::Invalid {
                proposal_id: request.candidate_id.clone(),
                reason: "the candidate is already promoted".to_string(),
                details: Vec::new(),
            });
        }
        self.store
            .validate_citations(&candidate.citations)
            .map_err(|error| ProposalError::Invalid {
                proposal_id: request.candidate_id.clone(),
                reason: "the candidate evidence does not validate".to_string(),
                details: vec![error.to_string()],
            })?;

        let now = Utc::now().to_rfc3339();
        let target = self.resolve_target(&request, &source)?;
        let assertion_id = StableId::generate(ASSERTION_ID_PREFIX)?
            .as_str()
            .to_string();
        let wiki_document = self.wiki_document(&target, &now)?;
        let source_path = source_path(&self.repository, &source.source.source_id);
        let after_document = document_with_assertion(
            &wiki_document,
            &assertion_id,
            &candidate,
            &source.source.source_id,
            &now,
        );
        let after_wiki_content = render_wiki_page(&after_document);
        let base_commit = git::head_commit(&self.repository)?;

        let target = ProposalTarget {
            assertion_id: assertion_id.clone(),
            source_before_sha256: read_optional(&source_path)?
                .map(|content| sha256_hex(content.as_bytes())),
            ..target
        };
        let evidence_chunk_ids = candidate
            .citations
            .iter()
            .map(|citation| citation.chunk_id.clone())
            .collect::<Vec<_>>();
        let validation_hash = validation_hash(&target, &candidate.citations, &candidate.text);
        let frontmatter = ProposalFrontmatter {
            proposal_id: proposal_id.clone(),
            title: format!("Promote candidate assertion {}", candidate.candidate_id),
            kind: ProposalKind::CandidateAssertionPromotion,
            status: ProposalStatus::Proposed,
            created_from: "extraction".to_string(),
            extraction_id: Some(candidate.extraction_record_id.clone()),
            candidate_id: Some(candidate.candidate_id.clone()),
            source_id: Some(source.source.source_id.clone()),
            target: target.clone(),
            affected_ids: vec![target.page_id.clone(), assertion_id.clone()],
            evidence_chunk_ids,
            sensitivity: self.config.sensitivity.default,
            base_commit: base_commit.clone(),
            validation_hash: Some(validation_hash.clone()),
            application: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let document = ProposalDocument {
            frontmatter,
            reason: request.reason.clone().unwrap_or_else(|| {
                format!(
                    "Promote candidate assertion {} into {}.",
                    candidate.candidate_id, target.page_title
                )
            }),
            evidence: render_evidence(&candidate),
            before: render_before(&target, &wiki_document),
            after: render_after(&target, &after_wiki_content),
            validation: render_validation("passed", &[], &now),
            application: render_application_pending(),
        };
        let path = self.proposal_path(&proposal_id);
        std::fs::write(&path, render_proposal(&document)).map_err(other_error)?;
        git::commit_paths(
            &self.repository,
            &self.config,
            std::slice::from_ref(&path),
            &format!("chore(proposals): propose {proposal_id}"),
        )?;
        let mut record = base_proposal_record(&document);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        self.store.save_candidate(&candidate_record(
            &candidate,
            &source.source.source_id,
            "proposed",
            Some(&proposal_id),
        ))?;
        self.view_of(&document)
    }

    /// Revalidates a proposal and applies it as one atomic authoritative change.
    pub async fn approve(
        &self,
        proposal_id: &str,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let _guard = self.apply_lock.lock().await;
        let Some(document) = self.read_document(proposal_id).map_err(|error| {
            ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: "the proposal frontmatter is invalid".to_string(),
                details: vec![error.to_string()],
            }
        })? else {
            return Err(ProposalError::NotFound {
                proposal_id: proposal_id.to_string(),
            });
        };
        if document.frontmatter.kind != ProposalKind::CandidateAssertionPromotion {
            return Err(ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: format!(
                    "proposal kind {} is not supported for approval yet",
                    document.frontmatter.kind.as_str()
                ),
                details: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Err(ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: "the proposal was already rejected".to_string(),
                details: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Applied {
            return self.replay_applied(&document);
        }

        let validation = match self.revalidate(&document) {
            Ok(validation) => validation,
            Err(error) => {
                self.record_validation_failure(&document, &error)?;
                return Err(error);
            }
        };
        self.apply(&document, &validation, actor).await
    }

    /// Rejects a proposal while preserving the candidate and the proposal history.
    pub async fn reject(
        &self,
        proposal_id: &str,
        actor: &str,
        reason: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let _guard = self.apply_lock.lock().await;
        let Some(document) = self.read_document(proposal_id).map_err(|error| {
            ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: "the proposal frontmatter is invalid".to_string(),
                details: vec![error.to_string()],
            }
        })? else {
            return Err(ProposalError::NotFound {
                proposal_id: proposal_id.to_string(),
            });
        };
        if document.frontmatter.status == ProposalStatus::Applied {
            return Err(ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: "an applied proposal cannot be rejected".to_string(),
                details: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Ok(self.rejected_outcome(&document));
        }
        let now = Utc::now().to_rfc3339();
        let mut rejected = document.clone();
        rejected.frontmatter.status = ProposalStatus::Rejected;
        rejected.frontmatter.updated_at = now.clone();
        rejected.frontmatter.application = Some(ProposalApplication {
            result: "rejected".to_string(),
            actor: actor.to_string(),
            at: now.clone(),
            base_commit: document.frontmatter.base_commit.clone(),
            commit_subject: None,
            error: None,
        });
        rejected.application = render_application(
            "rejected",
            actor,
            &now,
            document.frontmatter.base_commit.as_deref(),
            None,
            Some(reason),
        );
        let path = self.proposal_path(proposal_id);
        std::fs::write(&path, render_proposal(&rejected)).map_err(other_error)?;
        git::commit_paths(
            &self.repository,
            &self.config,
            std::slice::from_ref(&path),
            &format!("chore(proposals): reject {proposal_id}"),
        )?;
        let mut record = base_proposal_record(&rejected);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        Ok(self.rejected_outcome(&rejected))
    }

    async fn apply(
        &self,
        document: &ProposalDocument,
        validation: &ValidatedPromotion,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let now = Utc::now().to_rfc3339();
        let base_commit = git::head_commit(&self.repository)?;
        let commit_subject = format!(
            "feat(knowledge): promote {} to {}",
            document
                .frontmatter
                .candidate_id
                .clone()
                .unwrap_or_else(|| "candidate".to_string()),
            document.frontmatter.target.assertion_id
        );
        let mut applied = document.clone();
        applied.frontmatter.status = ProposalStatus::Applied;
        applied.frontmatter.updated_at = now.clone();
        applied.frontmatter.application = Some(ProposalApplication {
            result: "applied".to_string(),
            actor: actor.to_string(),
            at: now.clone(),
            base_commit: base_commit.clone(),
            commit_subject: Some(commit_subject.clone()),
            error: None,
        });
        applied.validation = render_validation("passed", &[], &now);
        applied.application = render_application(
            "applied",
            actor,
            &now,
            base_commit.as_deref(),
            Some(&commit_subject),
            None,
        );

        let proposal_path = self.proposal_path(&proposal_id);
        let wiki_path = wiki_page_path(&self.repository, &document.frontmatter.target.page_id);
        let source_path = source_path(
            &self.repository,
            document
                .frontmatter
                .source_id
                .as_deref()
                .unwrap_or_default(),
        );
        let original_wiki = read_optional(&wiki_path)?;
        let original_source = read_optional(&source_path)?;
        let original_proposal = read_optional(&proposal_path)?;
        let restore = [
            (&wiki_path, original_wiki.as_deref()),
            (&source_path, original_source.as_deref()),
            (&proposal_path, original_proposal.as_deref()),
        ];

        let write_result = (|| -> Result<(), ConfigError> {
            std::fs::write(&wiki_path, &validation.new_wiki_content).map_err(other_error)?;
            std::fs::write(&source_path, &validation.new_source_content).map_err(other_error)?;
            std::fs::write(&proposal_path, render_proposal(&applied)).map_err(other_error)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            self.restore_files(&restore);
            return Err(ProposalError::Config(error));
        }

        let paths = vec![wiki_path.clone(), source_path.clone(), proposal_path.clone()];
        let commit = match git::commit_paths(
            &self.repository,
            &self.config,
            &paths,
            &commit_subject,
        ) {
            Ok(commit) => commit,
            Err(error) => {
                self.restore_files(&restore);
                return Err(self.record_failure(document, actor, &error.to_string()));
            }
        };

        if self.fault == Some(ApplyFault::AfterCommitBeforeIndex) {
            return Err(ProposalError::Config(other_error(
                "the promotion was committed but the derived index update failed",
            )));
        }

        self.project_application(document, validation, &commit, actor)?;
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: "applied".to_string(),
            status: ProposalStatus::Applied,
            commit: Some(commit),
            assertion_id: Some(document.frontmatter.target.assertion_id.clone()),
            page_id: Some(document.frontmatter.target.page_id.clone()),
            candidate_id: document.frontmatter.candidate_id.clone(),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the candidate assertion was promoted into one canonical assertion"
                .to_string(),
        })
    }

    fn project_application(
        &self,
        document: &ProposalDocument,
        validation: &ValidatedPromotion,
        commit: &str,
        actor: &str,
    ) -> Result<(), ProposalError> {
        let target = &document.frontmatter.target;
        let candidate = &validation.candidate;
        let now = Utc::now().to_rfc3339();
        self.store.save_assertion(&AssertionRecord {
            assertion_id: target.assertion_id.clone(),
            page_id: target.page_id.clone(),
            candidate_id: document.frontmatter.candidate_id.clone(),
            source_id: document.frontmatter.source_id.clone(),
            label: validation.assertion.label.clone(),
            text: validation.assertion.text.clone(),
            status: "active".to_string(),
            confidence: Some(candidate.confidence),
            classification: Some(candidate.classification.clone()),
            evidence_chunk_ids: candidate
                .citations
                .iter()
                .map(|citation| citation.chunk_id.clone())
                .collect(),
            citations: candidate.citations.clone(),
            created_at: now.clone(),
            updated_at: now.clone(),
        })?;
        self.store
            .save_wiki_page(&wiki_page_record(&validation.wiki_document, &validation.new_wiki_content))?;
        self.store.save_candidate(&candidate_record(
            candidate,
            document
                .frontmatter
                .source_id
                .as_deref()
                .unwrap_or_default(),
            "accepted",
            document.frontmatter.candidate_id.as_deref(),
        ))?;
        self.store.save_source(&validation.source_document.source)?;
        let mut record = base_proposal_record(document);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some("applied".to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        self.store.save_proposal(&record)?;
        self.store
            .set_proposal_application(&document.frontmatter.proposal_id, commit)?;
        Ok(())
    }

    /// Rebuilds the derived index from an already applied proposal without a second commit.
    fn replay_applied(
        &self,
        document: &ProposalDocument,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let target = &document.frontmatter.target;
        let commit = self
            .store
            .get_proposal(&proposal_id)
            .ok()
            .flatten()
            .and_then(|record| record.application_commit)
            .or_else(|| {
                let application = document.frontmatter.application.as_ref()?;
                let subject = application.commit_subject.clone()?;
                let base = application
                    .base_commit
                    .clone()
                    .or_else(|| document.frontmatter.base_commit.clone());
                git::find_commit(&self.repository, &subject, base.as_deref())
                    .ok()
                    .flatten()
            });
        if let Some(commit) = &commit {
            self.replay_index(document, commit)?;
        }
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: "applied".to_string(),
            status: ProposalStatus::Applied,
            commit,
            assertion_id: Some(target.assertion_id.clone()),
            page_id: Some(target.page_id.clone()),
            candidate_id: document.frontmatter.candidate_id.clone(),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was already applied; the existing commit was reused"
                .to_string(),
        })
    }

    fn replay_index(
        &self,
        document: &ProposalDocument,
        commit: &str,
    ) -> Result<(), ProposalError> {
        let target = &document.frontmatter.target;
        let wiki_path = wiki_page_path(&self.repository, &target.page_id);
        let wiki_content = read_optional(&wiki_path)?.ok_or_else(|| {
            ProposalError::Config(other_error("the applied Wiki Page is missing"))
        })?;
        let wiki_document = parse_wiki_page(&wiki_content)?;
        let assertion = wiki_document
            .find_assertion(&target.assertion_id)
            .cloned()
            .ok_or_else(|| {
                ProposalError::Config(other_error(
                    "the applied assertion is missing from the Wiki Page",
                ))
            })?;
        let candidate_id = document
            .frontmatter
            .candidate_id
            .clone()
            .unwrap_or_default();
        let source = self
            .find_source_with_candidate(&candidate_id)?
            .ok_or_else(|| {
                ProposalError::Config(other_error("the promoted source no longer exists"))
            })?;
        let candidate = source
            .source
            .candidate_assertions
            .iter()
            .find(|candidate| candidate.candidate_id == candidate_id)
            .cloned()
            .ok_or_else(|| {
                ProposalError::Config(other_error("the promoted candidate no longer exists"))
            })?;
        let now = Utc::now().to_rfc3339();
        self.store.save_assertion(&AssertionRecord {
            assertion_id: assertion.assertion_id.clone(),
            page_id: target.page_id.clone(),
            candidate_id: document.frontmatter.candidate_id.clone(),
            source_id: document.frontmatter.source_id.clone(),
            label: assertion.label.clone(),
            text: assertion.text.clone(),
            status: assertion.status.clone(),
            confidence: Some(candidate.confidence),
            classification: Some(candidate.classification.clone()),
            evidence_chunk_ids: assertion.evidence_chunk_ids.clone(),
            citations: candidate.citations.clone(),
            created_at: now.clone(),
            updated_at: now.clone(),
        })?;
        self.store
            .save_wiki_page(&wiki_page_record(&wiki_document, &wiki_content))?;
        self.store.save_candidate(&candidate_record(
            &candidate,
            &source.source.source_id,
            "accepted",
            document.frontmatter.candidate_id.as_deref(),
        ))?;
        self.store.save_source(&source.source)?;
        let mut record = base_proposal_record(document);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some("applied".to_string());
        self.store.save_proposal(&record)?;
        self.store
            .set_proposal_application(&document.frontmatter.proposal_id, commit)?;
        Ok(())
    }

    fn record_validation_failure(
        &self,
        document: &ProposalDocument,
        error: &ProposalError,
    ) -> Result<(), ProposalError> {
        let details = match error {
            ProposalError::Invalid { details, .. } => details.clone(),
            _ => Vec::new(),
        };
        let now = Utc::now().to_rfc3339();
        let mut failed = document.clone();
        failed.frontmatter.updated_at = now.clone();
        failed.validation = render_validation("failed", &details, &now);
        failed.application = render_application(
            "failed",
            "system",
            &now,
            document.frontmatter.base_commit.as_deref(),
            None,
            Some(&error.to_string()),
        );
        std::fs::write(
            self.proposal_path(&document.frontmatter.proposal_id),
            render_proposal(&failed),
        )
        .map_err(other_error)?;
        let mut record = base_proposal_record(document);
        record.validation_result = Some("failed".to_string());
        record.validation_errors = details;
        self.store.save_proposal(&record)?;
        Ok(())
    }

    fn record_failure(
        &self,
        document: &ProposalDocument,
        actor: &str,
        error: &str,
    ) -> ProposalError {
        let now = Utc::now().to_rfc3339();
        let mut failed = document.clone();
        failed.frontmatter.status = ProposalStatus::Failed;
        failed.frontmatter.updated_at = now.clone();
        failed.frontmatter.application = Some(ProposalApplication {
            result: "failed".to_string(),
            actor: actor.to_string(),
            at: now.clone(),
            base_commit: document.frontmatter.base_commit.clone(),
            commit_subject: None,
            error: Some(error.to_string()),
        });
        failed.application = render_application(
            "failed",
            actor,
            &now,
            document.frontmatter.base_commit.as_deref(),
            None,
            Some(error),
        );
        let path = self.proposal_path(&document.frontmatter.proposal_id);
        let _ = std::fs::write(&path, render_proposal(&failed));
        let mut record = base_proposal_record(&failed);
        record.status = ProposalStatus::Failed.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some("failed".to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        record.application_error = Some(error.to_string());
        let _ = self.store.save_proposal(&record);
        ProposalError::Invalid {
            proposal_id: document.frontmatter.proposal_id.clone(),
            reason: "the promotion could not be applied".to_string(),
            details: vec![error.to_string()],
        }
    }

    fn restore_files(&self, files: &[(&PathBuf, Option<&str>)]) {
        for (path, original) in files {
            match original {
                Some(content) => {
                    let _ = std::fs::write(path, content);
                }
                None => {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
        let paths = files
            .iter()
            .map(|(path, _)| (*path).clone())
            .collect::<Vec<_>>();
        let _ = git::unstage(&self.repository, &paths);
    }

    fn revalidate(
        &self,
        document: &ProposalDocument,
    ) -> Result<ValidatedPromotion, ProposalError> {
        let target = &document.frontmatter.target;
        let candidate_id = document
            .frontmatter
            .candidate_id
            .clone()
            .unwrap_or_default();
        let source = self
            .find_source_with_candidate(&candidate_id)?
            .ok_or_else(|| self.invalid(document, vec![format!(
                "the candidate {candidate_id} does not resolve to a Source"
            )]))?;
        let candidate = source
            .source
            .candidate_assertions
            .iter()
            .find(|candidate| candidate.candidate_id == candidate_id)
            .cloned()
            .ok_or_else(|| self.invalid(document, vec![format!(
                "the candidate {candidate_id} does not resolve to a Source"
            )]))?;

        let mut errors = Vec::new();
        if candidate.lifecycle_status == "suspected_duplicate" {
            errors.push(
                "the candidate is marked suspected_duplicate and must be resolved first"
                    .to_string(),
            );
        }
        if candidate.lifecycle_status == "rejected" {
            errors.push("the candidate was rejected".to_string());
        }
        if !PROMOTABLE_CANDIDATE_STATUSES.contains(&candidate.lifecycle_status.as_str()) {
            errors.push(format!(
                "the candidate lifecycle {} is not promotable",
                candidate.lifecycle_status
            ));
        }

        let evidence_chunk_ids = candidate
            .citations
            .iter()
            .map(|citation| citation.chunk_id.clone())
            .collect::<BTreeSet<_>>();
        let proposal_chunk_ids = document
            .frontmatter
            .evidence_chunk_ids
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>();
        if evidence_chunk_ids != proposal_chunk_ids {
            errors.push("the evidence chunk set changed since the proposal was drafted".to_string());
        }
        if let Err(error) = self.store.validate_citations(&candidate.citations) {
            errors.push(error.to_string());
        }
        for citation in &candidate.citations {
            if citation.chunk_set_id != source.source.chunk_set_id {
                errors.push(format!(
                    "the citation for {} belongs to chunk set {}, not {}",
                    citation.chunk_id, citation.chunk_set_id, source.source.chunk_set_id
                ));
            }
        }

        let wiki_path = wiki_page_path(&self.repository, &target.page_id);
        let current_wiki = read_optional(&wiki_path)?;
        if target.new_page {
            if current_wiki.is_some() {
                errors.push(format!(
                    "the target page {} was created after the proposal was drafted",
                    target.page_id
                ));
            }
        } else {
            match (&current_wiki, &target.page_before_sha256) {
                (Some(content), Some(expected)) => {
                    let actual = sha256_hex(content.as_bytes());
                    if &actual != expected {
                        errors.push(
                            "the target page changed after the proposal was drafted, so the patch is ambiguous"
                                .to_string(),
                        );
                    }
                }
                (None, _) => errors.push(format!(
                    "the target page {} no longer exists",
                    target.page_id
                )),
                (Some(_), None) => errors.push(
                    "the target page appeared after the proposal was drafted, so the patch is ambiguous"
                        .to_string(),
                ),
            }
        }

        let source_path = source_path(&self.repository, &source.source.source_id);
        let source_before_hash = read_optional(&source_path)?
            .map(|content| sha256_hex(content.as_bytes()));
        if let (Some(expected), Some(actual)) = (&target.source_before_sha256, &source_before_hash)
            && expected != actual
        {
            errors.push(
                "the source page changed after the proposal was drafted, so the patch is ambiguous"
                    .to_string(),
            );
        }

        if self.store.get_assertion(&target.assertion_id)?.is_some() {
            errors.push(format!("the stable id {} is already in use", target.assertion_id));
        }

        let now = Utc::now().to_rfc3339();
        let wiki_document = match &current_wiki {
            Some(content) => match parse_wiki_page(content) {
                Ok(document) => document,
                Err(error) => {
                    errors.push(error.to_string());
                    WikiPageDocument::new(
                        target.page_id.clone(),
                        target.page_title.clone(),
                        "",
                        self.config.sensitivity.default,
                        now.clone(),
                    )
                }
            },
            None => WikiPageDocument::new(
                target.page_id.clone(),
                target.page_title.clone(),
                "",
                self.config.sensitivity.default,
                now.clone(),
            ),
        };
        if wiki_document.contains_text(&candidate.text) {
            errors.push(
                "the candidate text is already a canonical assertion on the target page".to_string(),
            );
        }
        if wiki_document.find_assertion(&target.assertion_id).is_some() {
            errors.push(format!("the stable id {} is already in use", target.assertion_id));
        }

        if !errors.is_empty() {
            return Err(self.invalid(document, errors));
        }

        let assertion = AssertionBlock {
            assertion_id: target.assertion_id.clone(),
            label: assertion_label(&candidate.text),
            text: candidate.text.clone(),
            source_id: Some(source.source.source_id.clone()),
            status: "active".to_string(),
            evidence_chunk_ids: candidate
                .citations
                .iter()
                .map(|citation| citation.chunk_id.clone())
                .collect(),
        };
        let mut new_wiki_document = wiki_document.clone();
        new_wiki_document.frontmatter.updated_at = now.clone();
        new_wiki_document.assertions.push(assertion.clone());
        let new_wiki_content = render_wiki_page(&new_wiki_document);

        let mut new_source_document = source.clone();
        new_source_document.source.updated_at = now.clone();
        if let Some(candidate) = new_source_document
            .source
            .candidate_assertions
            .iter_mut()
            .find(|candidate| candidate.candidate_id == candidate_id)
        {
            candidate.lifecycle_status = "accepted".to_string();
            candidate.promoted_assertion_id = Some(target.assertion_id.clone());
        }
        let new_source_content = render_source_page(&new_source_document.source);

        Ok(ValidatedPromotion {
            candidate,
            assertion,
            wiki_document: new_wiki_document,
            new_wiki_content,
            source_document: new_source_document,
            new_source_content,
        })
    }

    fn invalid(&self, document: &ProposalDocument, details: Vec<String>) -> ProposalError {
        ProposalError::Invalid {
            proposal_id: document.frontmatter.proposal_id.clone(),
            reason: "the proposal failed revalidation".to_string(),
            details,
        }
    }

    fn resolve_target(
        &self,
        request: &CandidatePromotionRequest,
        source: &SourceManifest,
    ) -> Result<ProposalTarget, ProposalError> {
        if let Some(page_id) = &request.target_page_id {
            let path = wiki_page_path(&self.repository, page_id);
            let content = read_optional(&path)?.ok_or_else(|| ProposalError::Invalid {
                proposal_id: page_id.clone(),
                reason: format!("the target page {page_id} does not exist"),
                details: Vec::new(),
            })?;
            let document = parse_wiki_page(&content)?;
            return Ok(ProposalTarget {
                page_id: document.frontmatter.page_id.clone(),
                page_title: document.frontmatter.title.clone(),
                new_page: false,
                page_before_sha256: Some(sha256_hex(content.as_bytes())),
                source_id: Some(source.source.source_id.clone()),
                source_before_sha256: None,
                assertion_id: String::new(),
            });
        }
        let title = request
            .new_page_title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| source.source.title.clone());
        let page_id = StableId::generate(PAGE_ID_PREFIX)?.as_str().to_string();
        Ok(ProposalTarget {
            page_id,
            page_title: title,
            new_page: true,
            page_before_sha256: None,
            source_id: Some(source.source.source_id.clone()),
            source_before_sha256: None,
            assertion_id: String::new(),
        })
    }

    fn wiki_document(
        &self,
        target: &ProposalTarget,
        timestamp: &str,
    ) -> Result<WikiPageDocument, ProposalError> {
        let path = wiki_page_path(&self.repository, &target.page_id);
        match read_optional(&path)? {
            Some(content) => Ok(parse_wiki_page(&content)?),
            None => Ok(WikiPageDocument::new(
                target.page_id.clone(),
                target.page_title.clone(),
                "",
                self.config.sensitivity.default,
                timestamp.to_string(),
            )),
        }
    }

    fn find_source_with_candidate(
        &self,
        candidate_id: &str,
    ) -> Result<Option<SourceManifest>, ConfigError> {
        for document in self.list_source_documents()? {
            if document
                .source
                .candidate_assertions
                .iter()
                .any(|candidate| candidate.candidate_id == candidate_id)
            {
                return Ok(Some(document));
            }
        }
        Ok(None)
    }

    fn list_source_documents(&self) -> Result<Vec<SourceManifest>, ConfigError> {
        let directory = self.repository.join("sources");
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

    fn list_documents(&self) -> Result<Vec<ProposalDocument>, ProposalError> {
        let directory = self.repository.join("proposals");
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
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            if let Ok(document) = parse_proposal(&content) {
                documents.push(document);
            }
        }
        Ok(documents)
    }

    fn read_document(&self, proposal_id: &str) -> Result<Option<ProposalDocument>, ConfigError> {
        let path = self.proposal_path(proposal_id);
        let Some(content) = read_optional(&path)? else {
            return Ok(None);
        };
        Ok(Some(parse_proposal(&content)?))
    }

    fn proposal_path(&self, proposal_id: &str) -> PathBuf {
        self.repository
            .join("proposals")
            .join(format!("{proposal_id}.md"))
    }

    fn view_of(&self, document: &ProposalDocument) -> Result<ProposalView, ProposalError> {
        let record = self.store.get_proposal(&document.frontmatter.proposal_id)?;
        Ok(ProposalView {
            proposal_id: document.frontmatter.proposal_id.clone(),
            title: document.frontmatter.title.clone(),
            kind: document.frontmatter.kind,
            status: document.frontmatter.status,
            created_from: document.frontmatter.created_from.clone(),
            candidate_id: document.frontmatter.candidate_id.clone(),
            source_id: document.frontmatter.source_id.clone(),
            extraction_id: document.frontmatter.extraction_id.clone(),
            target: document.frontmatter.target.clone(),
            affected_ids: document.frontmatter.affected_ids.clone(),
            evidence_chunk_ids: document.frontmatter.evidence_chunk_ids.clone(),
            sensitivity: document.frontmatter.sensitivity,
            base_commit: document.frontmatter.base_commit.clone(),
            validation_hash: document.frontmatter.validation_hash.clone(),
            validation_result: record
                .as_ref()
                .and_then(|record| record.validation_result.clone())
                .or(Some("passed".to_string())),
            validation_errors: record
                .as_ref()
                .map(|record| record.validation_errors.clone())
                .unwrap_or_default(),
            application: document.frontmatter.application.clone(),
            application_commit: record
                .as_ref()
                .and_then(|record| record.application_commit.clone()),
            reason: document.reason.clone(),
            evidence: document.evidence.clone(),
            before: document.before.clone(),
            after: document.after.clone(),
            created_at: document.frontmatter.created_at.clone(),
            updated_at: document.frontmatter.updated_at.clone(),
        })
    }

    fn rejected_outcome(&self, document: &ProposalDocument) -> ProposalApplicationOutcome {
        ProposalApplicationOutcome {
            proposal_id: document.frontmatter.proposal_id.clone(),
            result: "rejected".to_string(),
            status: ProposalStatus::Rejected,
            commit: None,
            assertion_id: Some(document.frontmatter.target.assertion_id.clone()),
            page_id: Some(document.frontmatter.target.page_id.clone()),
            candidate_id: document.frontmatter.candidate_id.clone(),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was rejected and its candidate lineage is preserved"
                .to_string(),
        }
    }
}

struct ValidatedPromotion {
    candidate: CandidateAssertion,
    assertion: AssertionBlock,
    wiki_document: WikiPageDocument,
    new_wiki_content: String,
    source_document: SourceManifest,
    new_source_content: String,
}

fn base_proposal_record(document: &ProposalDocument) -> ProposalRecord {
    let frontmatter = &document.frontmatter;
    let application = frontmatter.application.as_ref();
    ProposalRecord {
        proposal_id: frontmatter.proposal_id.clone(),
        kind: frontmatter.kind.as_str().to_string(),
        status: frontmatter.status.as_str().to_string(),
        title: frontmatter.title.clone(),
        candidate_id: frontmatter.candidate_id.clone(),
        source_id: frontmatter.source_id.clone(),
        target_page_id: Some(frontmatter.target.page_id.clone()),
        assertion_id: Some(frontmatter.target.assertion_id.clone()),
        affected_ids: frontmatter.affected_ids.clone(),
        evidence_chunk_ids: frontmatter.evidence_chunk_ids.clone(),
        validation_hash: frontmatter.validation_hash.clone(),
        validation_result: None,
        validation_errors: Vec::new(),
        application_result: application.map(|application| application.result.clone()),
        application_commit: None,
        application_actor: application.map(|application| application.actor.clone()),
        application_at: application.map(|application| application.at.clone()),
        application_error: application.and_then(|application| application.error.clone()),
        created_at: frontmatter.created_at.clone(),
        updated_at: frontmatter.updated_at.clone(),
    }
}

fn candidate_record(
    candidate: &CandidateAssertion,
    source_id: &str,
    status: &str,
    proposal_id: Option<&str>,
) -> CandidateRecord {
    CandidateRecord {
        candidate_id: candidate.candidate_id.clone(),
        kind: "assertion".to_string(),
        source_id: source_id.to_string(),
        extraction_id: candidate.extraction_record_id.clone(),
        status: status.to_string(),
        proposal_id: proposal_id.map(str::to_string),
        confidence: candidate.confidence,
    }
}

fn wiki_page_record(document: &WikiPageDocument, content: &str) -> WikiPageRecord {
    WikiPageRecord {
        page_id: document.frontmatter.page_id.clone(),
        title: document.frontmatter.title.clone(),
        language: document.frontmatter.language.clone(),
        primary_area: document.frontmatter.primary_area.clone(),
        topics: document.frontmatter.topics.clone(),
        sensitivity: document.frontmatter.sensitivity.as_str().to_string(),
        status: document.frontmatter.status.clone(),
        assertion_count: document.assertions.len(),
        content_sha256: sha256_hex(content.as_bytes()),
        created_at: document.frontmatter.created_at.clone(),
        updated_at: document.frontmatter.updated_at.clone(),
    }
}

fn document_with_assertion(
    document: &WikiPageDocument,
    assertion_id: &str,
    candidate: &CandidateAssertion,
    source_id: &str,
    timestamp: &str,
) -> WikiPageDocument {
    let mut updated = document.clone();
    updated.frontmatter.updated_at = timestamp.to_string();
    updated.assertions.push(AssertionBlock {
        assertion_id: assertion_id.to_string(),
        label: assertion_label(&candidate.text),
        text: candidate.text.clone(),
        source_id: Some(source_id.to_string()),
        status: "active".to_string(),
        evidence_chunk_ids: candidate
            .citations
            .iter()
            .map(|citation| citation.chunk_id.clone())
            .collect(),
    });
    updated
}

fn render_evidence(candidate: &CandidateAssertion) -> String {
    let mut evidence = String::new();
    for citation in &candidate.citations {
        evidence.push_str(&format!(
            "- `{}` in chunk set `{}` (sha256 `{}`)\n",
            citation.chunk_id, citation.chunk_set_id, citation.content_sha256
        ));
    }
    evidence.push_str(&format!(
        "- confidence: {:.2}\n- classification: {}\n- extraction: {}\n",
        candidate.confidence, candidate.classification, candidate.extraction_record_id
    ));
    evidence.trim_end().to_string()
}

fn render_before(target: &ProposalTarget, document: &WikiPageDocument) -> String {
    let mut before = format!("### {}\n\n", target.page_id);
    match &target.page_before_sha256 {
        Some(hash) => before.push_str(&format!(
            "sha256: {hash}\n\nassertions: {}\n\n",
            document.assertions.len()
        )),
        None => before.push_str("(absent)\n\n"),
    }
    if let Some(source_id) = &target.source_id {
        before.push_str(&format!("### source {source_id}\n\n"));
        match &target.source_before_sha256 {
            Some(hash) => before.push_str(&format!("sha256: {hash}\n")),
            None => before.push_str("(absent)\n"),
        }
    }
    before.trim_end().to_string()
}

fn render_after(target: &ProposalTarget, wiki_content: &str) -> String {
    let mut after = format!("### {}\n\n", target.page_id);
    after.push_str(wiki_content.trim_end());
    after.push_str("\n\n");
    if let Some(source_id) = &target.source_id {
        after.push_str(&format!("### source {source_id}\n\n"));
        after.push_str(&format!(
            "- candidate status: accepted\n- assertion: `{}`\n",
            target.assertion_id
        ));
    }
    after.trim_end().to_string()
}

fn render_validation(result: &str, errors: &[String], timestamp: &str) -> String {
    let mut validation = format!(
        "- profile: candidate_assertion_promotion-v1\n- validated_at: {timestamp}\n- result: {result}\n"
    );
    if errors.is_empty() {
        validation.push_str("- errors: none\n");
    } else {
        validation.push_str("- errors:\n");
        for error in errors {
            validation.push_str(&format!("  - {error}\n"));
        }
    }
    validation.trim_end().to_string()
}

fn render_application_pending() -> String {
    "- result: pending\n- actor: -\n- applied_at: -\n- base commit: -\n- commit subject: -\n- error: none\n- index update: pending"
        .to_string()
}

fn render_application(
    result: &str,
    actor: &str,
    timestamp: &str,
    base_commit: Option<&str>,
    commit_subject: Option<&str>,
    error: Option<&str>,
) -> String {
    let mut application = format!(
        "- result: {result}\n- actor: {actor}\n- applied_at: {timestamp}\n"
    );
    application.push_str(&format!(
        "- base commit: {}\n",
        base_commit.unwrap_or("-")
    ));
    application.push_str(&format!(
        "- commit subject: {}\n",
        commit_subject.unwrap_or("-")
    ));
    application.push_str(&format!("- error: {}\n", error.unwrap_or("none")));
    application.push_str("- index update: applied");
    application.trim_end().to_string()
}

pub fn render_proposal(document: &ProposalDocument) -> String {
    let frontmatter = serde_yaml::to_string(&document.frontmatter)
        .map_err(other_error)
        .unwrap_or_default();
    let mut proposal = format!("---\n{}\n---\n\n", frontmatter.trim_end());
    proposal.push_str(&format!("## Reason\n\n{}\n\n", document.reason.trim()));
    proposal.push_str(&format!("## Evidence\n\n{}\n\n", document.evidence.trim()));
    proposal.push_str(&format!("## Before\n\n{}\n\n", document.before.trim()));
    proposal.push_str(&format!("## After\n\n{}\n\n", document.after.trim()));
    proposal.push_str(&format!(
        "## Validation\n\n{}\n\n",
        document.validation.trim()
    ));
    proposal.push_str(&format!(
        "## Application\n\n{}\n",
        document.application.trim()
    ));
    proposal
}

pub fn parse_proposal(content: &str) -> Result<ProposalDocument, ConfigError> {
    let (frontmatter_text, body) = split_frontmatter(content)?;
    let frontmatter: ProposalFrontmatter =
        serde_yaml::from_str(frontmatter_text).map_err(other_error)?;
    let sections = split_sections(body);
    let section = |name: &str| {
        sections
            .iter()
            .find(|(heading, _)| heading == name)
            .map(|(_, content)| content.trim().to_string())
            .unwrap_or_default()
    };
    Ok(ProposalDocument {
        frontmatter,
        reason: section("## Reason"),
        evidence: section("## Evidence"),
        before: section("## Before"),
        after: section("## After"),
        validation: section("## Validation"),
        application: section("## Application"),
    })
}

fn split_frontmatter(content: &str) -> Result<(&str, &str), ConfigError> {
    let content = content.trim_start();
    let rest = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))
        .ok_or_else(|| other_error("the proposal has no YAML frontmatter"))?;
    let end = rest
        .find("\n---")
        .ok_or_else(|| other_error("the proposal frontmatter is unterminated"))?;
    let frontmatter = &rest[..end];
    let body = rest[end + 4..].trim_start_matches(['\n', '\r']);
    Ok((frontmatter, body))
}

fn split_sections(body: &str) -> Vec<(String, String)> {
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut heading: Option<String> = None;
    let mut content = String::new();
    for line in body.lines() {
        if line.starts_with("## ") {
            if let Some(heading) = heading.take() {
                sections.push((heading, content.clone()));
            }
            heading = Some(line.trim().to_string());
            content.clear();
            continue;
        }
        content.push_str(line);
        content.push('\n');
    }
    if let Some(heading) = heading {
        sections.push((heading, content));
    }
    sections
}

fn source_path(repository: &Path, source_id: &str) -> PathBuf {
    repository.join("sources").join(format!("{source_id}.md"))
}

fn read_optional(path: &Path) -> Result<Option<String>, ConfigError> {
    if !path.exists() {
        return Ok(None);
    }
    Ok(Some(std::fs::read_to_string(path).map_err(other_error)?))
}

fn sha256_hex(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    format!("{:x}", hasher.finalize())
}

fn validation_hash(
    target: &ProposalTarget,
    citations: &[CitationReference],
    candidate_text: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(candidate_text.as_bytes());
    hasher.update([0]);
    hasher.update(target.page_id.as_bytes());
    hasher.update([0]);
    hasher.update(target.assertion_id.as_bytes());
    for citation in citations {
        hasher.update([0]);
        hasher.update(citation.chunk_id.as_bytes());
        hasher.update([0]);
        hasher.update(citation.content_sha256.as_bytes());
    }
    if let Some(hash) = &target.page_before_sha256 {
        hasher.update([0]);
        hasher.update(hash.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

impl RuntimeStore {
    pub fn save_proposal(&self, record: &ProposalRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO proposals (proposal_id, kind, status, title, candidate_id, source_id, target_page_id, assertion_id, affected_ids_json, evidence_chunk_ids_json, validation_hash, validation_result, validation_errors_json, application_result, application_commit, application_actor, application_at, application_error, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
                 ON CONFLICT(proposal_id) DO UPDATE SET
                   kind = excluded.kind,
                   status = excluded.status,
                   title = excluded.title,
                   candidate_id = excluded.candidate_id,
                   source_id = excluded.source_id,
                   target_page_id = excluded.target_page_id,
                   assertion_id = excluded.assertion_id,
                   affected_ids_json = excluded.affected_ids_json,
                   evidence_chunk_ids_json = excluded.evidence_chunk_ids_json,
                   validation_hash = excluded.validation_hash,
                   validation_result = COALESCE(excluded.validation_result, proposals.validation_result),
                   validation_errors_json = excluded.validation_errors_json,
                   application_result = COALESCE(excluded.application_result, proposals.application_result),
                   application_commit = COALESCE(excluded.application_commit, proposals.application_commit),
                   application_actor = COALESCE(excluded.application_actor, proposals.application_actor),
                   application_at = COALESCE(excluded.application_at, proposals.application_at),
                   application_error = excluded.application_error,
                   updated_at = excluded.updated_at",
                rusqlite::params![
                    record.proposal_id,
                    record.kind,
                    record.status,
                    record.title,
                    record.candidate_id,
                    record.source_id,
                    record.target_page_id,
                    record.assertion_id,
                    serde_json::to_string(&record.affected_ids).map_err(other_error)?,
                    serde_json::to_string(&record.evidence_chunk_ids).map_err(other_error)?,
                    record.validation_hash,
                    record.validation_result,
                    serde_json::to_string(&record.validation_errors).map_err(other_error)?,
                    record.application_result,
                    record.application_commit,
                    record.application_actor,
                    record.application_at,
                    record.application_error,
                    record.created_at,
                    record.updated_at
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn set_proposal_application(
        &self,
        proposal_id: &str,
        commit: &str,
    ) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "UPDATE proposals SET application_commit = ?2 WHERE proposal_id = ?1",
                rusqlite::params![proposal_id, commit],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_proposal(&self, proposal_id: &str) -> Result<Option<ProposalRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT proposal_id, kind, status, title, candidate_id, source_id, target_page_id, assertion_id, affected_ids_json, evidence_chunk_ids_json, validation_hash, validation_result, validation_errors_json, application_result, application_commit, application_actor, application_at, application_error, created_at, updated_at FROM proposals WHERE proposal_id = ?1",
                [proposal_id],
                map_proposal,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn list_proposals(&self) -> Result<Vec<ProposalRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT proposal_id, kind, status, title, candidate_id, source_id, target_page_id, assertion_id, affected_ids_json, evidence_chunk_ids_json, validation_hash, validation_result, validation_errors_json, application_result, application_commit, application_actor, application_at, application_error, created_at, updated_at FROM proposals ORDER BY created_at, proposal_id")
            .map_err(other_error)?;
        statement
            .query_map([], map_proposal)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn save_assertion(&self, record: &AssertionRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO assertions (assertion_id, page_id, candidate_id, source_id, label, text, status, confidence, classification, evidence_chunk_ids_json, citations_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
                 ON CONFLICT(assertion_id) DO UPDATE SET
                   page_id = excluded.page_id,
                   candidate_id = excluded.candidate_id,
                   source_id = excluded.source_id,
                   label = excluded.label,
                   text = excluded.text,
                   status = excluded.status,
                   confidence = excluded.confidence,
                   classification = excluded.classification,
                   evidence_chunk_ids_json = excluded.evidence_chunk_ids_json,
                   citations_json = excluded.citations_json,
                   updated_at = excluded.updated_at",
                rusqlite::params![
                    record.assertion_id,
                    record.page_id,
                    record.candidate_id,
                    record.source_id,
                    record.label,
                    record.text,
                    record.status,
                    record.confidence,
                    record.classification,
                    serde_json::to_string(&record.evidence_chunk_ids).map_err(other_error)?,
                    serde_json::to_string(&record.citations).map_err(other_error)?,
                    record.created_at,
                    record.updated_at
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_assertion(&self, assertion_id: &str) -> Result<Option<AssertionRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT assertion_id, page_id, candidate_id, source_id, label, text, status, confidence, classification, evidence_chunk_ids_json, citations_json, created_at, updated_at FROM assertions WHERE assertion_id = ?1",
                [assertion_id],
                map_assertion,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn list_assertions(&self) -> Result<Vec<AssertionRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT assertion_id, page_id, candidate_id, source_id, label, text, status, confidence, classification, evidence_chunk_ids_json, citations_json, created_at, updated_at FROM assertions ORDER BY created_at, assertion_id")
            .map_err(other_error)?;
        statement
            .query_map([], map_assertion)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn save_wiki_page(&self, record: &WikiPageRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO wiki_pages (page_id, title, language, primary_area, topics_json, sensitivity, status, assertion_count, content_sha256, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(page_id) DO UPDATE SET
                   title = excluded.title,
                   language = excluded.language,
                   primary_area = excluded.primary_area,
                   topics_json = excluded.topics_json,
                   sensitivity = excluded.sensitivity,
                   status = excluded.status,
                   assertion_count = excluded.assertion_count,
                   content_sha256 = excluded.content_sha256,
                   updated_at = excluded.updated_at",
                rusqlite::params![
                    record.page_id,
                    record.title,
                    record.language,
                    record.primary_area,
                    serde_json::to_string(&record.topics).map_err(other_error)?,
                    record.sensitivity,
                    record.status,
                    record.assertion_count as i64,
                    record.content_sha256,
                    record.created_at,
                    record.updated_at
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn list_wiki_pages(&self) -> Result<Vec<WikiPageRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT page_id, title, language, primary_area, topics_json, sensitivity, status, assertion_count, content_sha256, created_at, updated_at FROM wiki_pages ORDER BY created_at, page_id")
            .map_err(other_error)?;
        statement
            .query_map([], map_wiki_page)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn save_candidate(&self, record: &CandidateRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO candidates (candidate_id, kind, source_id, extraction_id, status, proposal_id, confidence)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(candidate_id) DO UPDATE SET
                   kind = excluded.kind,
                   source_id = excluded.source_id,
                   extraction_id = excluded.extraction_id,
                   status = excluded.status,
                   proposal_id = COALESCE(excluded.proposal_id, candidates.proposal_id),
                   confidence = excluded.confidence",
                rusqlite::params![
                    record.candidate_id,
                    record.kind,
                    record.source_id,
                    record.extraction_id,
                    record.status,
                    record.proposal_id,
                    record.confidence
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_candidate(&self, candidate_id: &str) -> Result<Option<CandidateRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT candidate_id, kind, source_id, extraction_id, status, proposal_id, confidence FROM candidates WHERE candidate_id = ?1",
                [candidate_id],
                map_candidate,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn list_candidates(&self) -> Result<Vec<CandidateRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT candidate_id, kind, source_id, extraction_id, status, proposal_id, confidence FROM candidates ORDER BY candidate_id")
            .map_err(other_error)?;
        statement
            .query_map([], map_candidate)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }
}

fn map_proposal(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProposalRecord> {
    let affected_ids: String = row.get(8)?;
    let evidence_chunk_ids: String = row.get(9)?;
    let validation_errors: String = row.get(12)?;
    Ok(ProposalRecord {
        proposal_id: row.get(0)?,
        kind: row.get(1)?,
        status: row.get(2)?,
        title: row.get(3)?,
        candidate_id: row.get(4)?,
        source_id: row.get(5)?,
        target_page_id: row.get(6)?,
        assertion_id: row.get(7)?,
        affected_ids: serde_json::from_str(&affected_ids).map_err(json_conversion_error(8))?,
        evidence_chunk_ids: serde_json::from_str(&evidence_chunk_ids)
            .map_err(json_conversion_error(9))?,
        validation_hash: row.get(10)?,
        validation_result: row.get(11)?,
        validation_errors: serde_json::from_str(&validation_errors)
            .map_err(json_conversion_error(12))?,
        application_result: row.get(13)?,
        application_commit: row.get(14)?,
        application_actor: row.get(15)?,
        application_at: row.get(16)?,
        application_error: row.get(17)?,
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

fn map_assertion(row: &rusqlite::Row<'_>) -> rusqlite::Result<AssertionRecord> {
    let evidence_chunk_ids: String = row.get(9)?;
    let citations: String = row.get(10)?;
    Ok(AssertionRecord {
        assertion_id: row.get(0)?,
        page_id: row.get(1)?,
        candidate_id: row.get(2)?,
        source_id: row.get(3)?,
        label: row.get(4)?,
        text: row.get(5)?,
        status: row.get(6)?,
        confidence: row.get(7)?,
        classification: row.get(8)?,
        evidence_chunk_ids: serde_json::from_str(&evidence_chunk_ids)
            .map_err(json_conversion_error(9))?,
        citations: serde_json::from_str(&citations).map_err(json_conversion_error(10))?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

fn map_wiki_page(row: &rusqlite::Row<'_>) -> rusqlite::Result<WikiPageRecord> {
    let topics: String = row.get(4)?;
    Ok(WikiPageRecord {
        page_id: row.get(0)?,
        title: row.get(1)?,
        language: row.get(2)?,
        primary_area: row.get(3)?,
        topics: serde_json::from_str(&topics).map_err(json_conversion_error(4))?,
        sensitivity: row.get(5)?,
        status: row.get(6)?,
        assertion_count: row.get::<_, i64>(7)?.max(0) as usize,
        content_sha256: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
    })
}

fn map_candidate(row: &rusqlite::Row<'_>) -> rusqlite::Result<CandidateRecord> {
    Ok(CandidateRecord {
        candidate_id: row.get(0)?,
        kind: row.get(1)?,
        source_id: row.get(2)?,
        extraction_id: row.get(3)?,
        status: row.get(4)?,
        proposal_id: row.get(5)?,
        confidence: row.get(6)?,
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

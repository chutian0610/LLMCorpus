use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    areas::{
        AREA_ID_PREFIX, AreaPageDocument, area_page_path, list_area_documents, parse_area_page,
        render_area_page,
    },
    chunks::CitationReference,
    config::{Config, Sensitivity},
    disputes::{
        DISPUTE_ID_PREFIX, DISPUTE_STATUSES, DisputePageDocument, dispute_page_path,
        list_dispute_documents, render_dispute_page,
    },
    extraction::{
        CandidateAreaHint, CandidateAssertion, CandidateRelationship, SourceManifest,
        parse_source_manifest, render_source_page,
    },
    git,
    ids::StableId,
    markdown::{extract_fenced, fence_content, split_frontmatter, split_sections},
    relationships::{
        RELATIONSHIP_ID_PREFIX, RelationshipRecord, relationship_path, render_relationship,
        validate_relation_type,
    },
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
    search::page_search_documents,
    wiki::{
        AssertionBlock, WikiPageDocument, WikiPageSource, assertion_label, list_wiki_documents,
        parse_wiki_page, render_wiki_page, wiki_page_path,
    },
};

pub const PROPOSAL_ID_PREFIX: &str = "proposal_";
pub const ASSERTION_ID_PREFIX: &str = "as_";
pub const PAGE_ID_PREFIX: &str = "page_";
pub const PROMOTABLE_CANDIDATE_STATUSES: [&str; 3] = ["new", "validated", "proposed"];

/// The lifecycle statuses of a Candidate Relationship that may still be promoted.
pub const PROMOTABLE_RELATIONSHIP_STATUSES: [&str; 3] = ["new", "validated", "proposed"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalKind {
    CandidateAssertionPromotion,
    CandidateRelationshipPromotion,
    CandidateAreaPromotion,
    AreaAssignment,
    HumanEdit,
    FeedbackCandidate,
    LifecycleChange,
    DisputeCreation,
    DisputeResolution,
}

impl ProposalKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProposalKind::CandidateAssertionPromotion => "candidate_assertion_promotion",
            ProposalKind::CandidateRelationshipPromotion => "candidate_relationship_promotion",
            ProposalKind::CandidateAreaPromotion => "candidate_area_promotion",
            ProposalKind::AreaAssignment => "area_assignment",
            ProposalKind::HumanEdit => "human_edit",
            ProposalKind::FeedbackCandidate => "feedback_candidate",
            ProposalKind::LifecycleChange => "lifecycle_change",
            ProposalKind::DisputeCreation => "dispute_creation",
            ProposalKind::DisputeResolution => "dispute_resolution",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "candidate_assertion_promotion" => Some(ProposalKind::CandidateAssertionPromotion),
            "candidate_relationship_promotion" => {
                Some(ProposalKind::CandidateRelationshipPromotion)
            }
            "candidate_area_promotion" => Some(ProposalKind::CandidateAreaPromotion),
            "area_assignment" => Some(ProposalKind::AreaAssignment),
            "human_edit" => Some(ProposalKind::HumanEdit),
            "feedback_candidate" => Some(ProposalKind::FeedbackCandidate),
            "lifecycle_change" => Some(ProposalKind::LifecycleChange),
            "dispute_creation" => Some(ProposalKind::DisputeCreation),
            "dispute_resolution" => Some(ProposalKind::DisputeResolution),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    Drafted,
    Proposed,
    Approved,
    Applied,
    Rejected,
    Failed,
    Obsolete,
}

impl ProposalStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ProposalStatus::Drafted => "drafted",
            ProposalStatus::Proposed => "proposed",
            ProposalStatus::Approved => "approved",
            ProposalStatus::Applied => "applied",
            ProposalStatus::Rejected => "rejected",
            ProposalStatus::Failed => "failed",
            ProposalStatus::Obsolete => "obsolete",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "drafted" => Some(ProposalStatus::Drafted),
            "proposed" => Some(ProposalStatus::Proposed),
            "approved" => Some(ProposalStatus::Approved),
            "applied" => Some(ProposalStatus::Applied),
            "rejected" => Some(ProposalStatus::Rejected),
            "failed" => Some(ProposalStatus::Failed),
            "obsolete" => Some(ProposalStatus::Obsolete),
            _ => None,
        }
    }
}

impl std::str::FromStr for ProposalStatus {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        ProposalStatus::parse(value).ok_or(())
    }
}

impl std::str::FromStr for ProposalKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        ProposalKind::parse(value).ok_or(())
    }
}

/// The controlled risk vocabulary of a Change Proposal.
pub const PROPOSAL_RISKS: [&str; 3] = ["low", "medium", "high"];

/// The controlled outcome vocabulary of a Change Proposal application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplicationResult {
    Applied,
    Rejected,
    Failed,
}

impl ApplicationResult {
    pub fn as_str(&self) -> &'static str {
        match self {
            ApplicationResult::Applied => "applied",
            ApplicationResult::Rejected => "rejected",
            ApplicationResult::Failed => "failed",
        }
    }
}

/// One problem found while revalidating a proposal before it is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationIssue {
    /// The proposal can never be applied as drafted, so it becomes obsolete.
    Ambiguous(String),
    /// The proposal can be reviewed and applied again once the problem is fixed.
    Invalid(String),
}

impl ValidationIssue {
    pub fn message(&self) -> &str {
        match self {
            ValidationIssue::Ambiguous(message) | ValidationIssue::Invalid(message) => message,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalTarget {
    /// The Stable ID of the object the proposal changes.
    #[serde(alias = "page_id")]
    pub object_id: String,
    /// The human readable title of the object the proposal changes.
    #[serde(alias = "page_title")]
    pub object_title: String,
    /// The object type, such as `wiki_page` or `source_page`.
    #[serde(default)]
    pub object_type: String,
    /// The repository-relative path of the changed file.
    #[serde(default)]
    pub file_path: Option<String>,
    /// Reports whether the proposal creates the object.
    #[serde(alias = "new_page")]
    pub new_object: bool,
    /// The hash of the authoritative content before the change.
    #[serde(alias = "page_before_sha256")]
    pub before_sha256: Option<String>,
    pub source_id: Option<String>,
    pub candidate_status_before: Option<String>,
    pub assertion_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalApplication {
    pub result: ApplicationResult,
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
    pub author: String,
    pub risk: String,
    pub extraction_id: Option<String>,
    pub candidate_id: Option<String>,
    pub source_id: Option<String>,
    pub target: ProposalTarget,
    pub affected_ids: Vec<String>,
    pub evidence_chunk_ids: Vec<String>,
    pub sensitivity: Sensitivity,
    pub base_commit: Option<String>,
    pub validation_hash: Option<String>,
    pub validation_result: Option<String>,
    pub check_results: Vec<String>,
    pub approver: Option<String>,
    pub applied_commit_subject: Option<String>,
    pub application: Option<ProposalApplication>,
    #[serde(default)]
    pub dispute_target_status: Option<String>,
    #[serde(default)]
    pub dispute_outcome: Option<String>,
    #[serde(default)]
    pub dispute_synthesis: Option<DisputeSynthesisAssertion>,
    #[serde(default)]
    pub dispute_side_a_assertion_id: Option<String>,
    #[serde(default)]
    pub dispute_side_b_assertion_id: Option<String>,
    #[serde(default)]
    pub dispute_citations: Vec<CitationReference>,
    #[serde(default)]
    pub dispute_selected_assertion_id: Option<String>,
    #[serde(default)]
    pub dispute_temporal_scope: Option<String>,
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
    pub author: String,
    pub risk: String,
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
    /// The raw validation output recorded in the proposal.
    pub validation: String,
    pub approver: Option<String>,
    pub applied_commit_subject: Option<String>,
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
    pub result: ApplicationResult,
    pub status: ProposalStatus,
    pub commit: Option<String>,
    pub assertion_id: Option<String>,
    pub object_id: Option<String>,
    pub candidate_id: Option<String>,
    pub validation_hash: Option<String>,
    pub errors: Vec<String>,
    pub message: String,
}

/// One direct Markdown edit that the daemon turns into a Human Edit Proposal.
#[derive(Debug, Clone)]
pub struct HumanEditRequest {
    pub file_path: String,
    pub object_id: String,
    pub object_type: String,
    pub object_title: String,
    pub new_object: bool,
    pub before_content: Option<String>,
    pub after_content: String,
    pub affected_ids: Vec<String>,
    pub validation: crate::edits::EditValidation,
    pub base_commit: Option<String>,
    pub actor: String,
    pub reason: String,
}

/// One Candidate Relationship that a reviewer wants to promote.
#[derive(Debug, Clone)]
pub struct CandidateRelationshipPromotionRequest {
    pub candidate_relationship_id: String,
    pub reason: Option<String>,
    pub actor: String,
}

/// One Candidate Area hint that a reviewer wants to confirm as an Area.
#[derive(Debug, Clone)]
pub struct CandidateAreaPromotionRequest {
    pub candidate_area_id: String,
    pub target_area_id: Option<String>,
    pub reason: Option<String>,
    pub actor: String,
}

/// One reviewed Source or Wiki classification change.
#[derive(Debug, Clone)]
pub struct AreaAssignmentRequest {
    pub object_id: String,
    pub primary_area_id: Option<String>,
    pub topics: Vec<String>,
    pub reason: Option<String>,
    pub actor: String,
}

/// One reviewed dispute between two existing canonical Assertions.
#[derive(Debug, Clone, Deserialize)]
pub struct DisputeCreationRequest {
    pub title: String,
    pub side_a_assertion_id: String,
    pub side_b_assertion_id: String,
    pub temporal_scope: Option<String>,
    pub citations: Vec<CitationReference>,
    pub reason: Option<String>,
    pub actor: String,
}

/// The controlled result of an Assertion dispute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisputeResolutionOutcome {
    For,
    Against,
    Synthesis,
    Temporal,
    Obsolete,
}

impl DisputeResolutionOutcome {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::For => "resolved_for",
            Self::Against => "resolved_against",
            Self::Synthesis => "resolved_synthesis",
            Self::Temporal => "resolved_temporal",
            Self::Obsolete => "resolved_obsolete",
        }
    }
}

/// The next controlled lifecycle state requested by a dispute resolution proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisputeTargetStatus {
    Resolving,
    Resolved,
    Obsolete,
}

impl DisputeTargetStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Resolving => "resolving",
            Self::Resolved => "resolved",
            Self::Obsolete => "obsolete",
        }
    }
}

/// A new canonical Assertion created by a synthesis resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisputeSynthesisAssertion {
    pub target_page_id: String,
    pub text: String,
    pub citations: Vec<CitationReference>,
}

/// One reviewed lifecycle transition or resolution of a Dispute.
#[derive(Debug, Clone, Deserialize)]
pub struct DisputeResolutionRequest {
    pub dispute_id: String,
    pub target_status: DisputeTargetStatus,
    pub outcome: Option<DisputeResolutionOutcome>,
    pub selected_assertion_id: Option<String>,
    pub temporal_scope: Option<String>,
    pub synthesis: Option<DisputeSynthesisAssertion>,
    pub reason: Option<String>,
    pub actor: String,
}

#[derive(Debug, Error)]
pub enum ProposalError {
    #[error("proposal {proposal_id} does not exist")]
    NotFound { proposal_id: String },
    #[error("candidate {candidate_id} does not exist")]
    CandidateNotFound { candidate_id: String },
    #[error("candidate relationship {candidate_relationship_id} cannot be promoted: {reason}")]
    CandidateRelationship {
        candidate_relationship_id: String,
        reason: String,
    },
    #[error("candidate area {candidate_area_id} cannot be promoted: {reason}")]
    CandidateArea {
        candidate_area_id: String,
        reason: String,
    },
    #[error("dispute {dispute_id} cannot be changed: {reason}")]
    Dispute { dispute_id: String, reason: String },
    #[error("proposal {proposal_id} cannot be approved: {reason}")]
    Invalid {
        proposal_id: String,
        reason: String,
        issues: Vec<ValidationIssue>,
    },
    #[error(transparent)]
    Config(#[from] ConfigError),
}

impl ProposalError {
    /// The individual problems that made the proposal inapplicable.
    pub fn details(&self) -> Vec<String> {
        match self {
            ProposalError::Invalid { issues, .. } => issues
                .iter()
                .map(|issue| issue.message().to_string())
                .collect(),
            ProposalError::CandidateRelationship { reason, .. } => vec![reason.clone()],
            ProposalError::CandidateArea { reason, .. } => vec![reason.clone()],
            ProposalError::Dispute { reason, .. } => vec![reason.clone()],
            _ => Vec::new(),
        }
    }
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
    /// The Stable ID of the object the proposal targets.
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
pub struct ObjectRecord {
    pub object_id: String,
    pub object_type: String,
    pub file_path: String,
    pub title: String,
    pub status: String,
    pub sensitivity: Option<Sensitivity>,
    pub updated_at: String,
    pub content_hash: String,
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
        let Some(document) =
            self.read_document(proposal_id)
                .map_err(|error| ProposalError::Invalid {
                    proposal_id: proposal_id.to_string(),
                    reason: "the proposal frontmatter is invalid".to_string(),
                    issues: vec![ValidationIssue::Invalid(error.to_string())],
                })?
        else {
            return Ok(None);
        };
        Ok(Some(self.view_of(&document)?))
    }

    /// Drafts one promotion proposal for exactly one Candidate Assertion.
    pub fn create_candidate_promotion(
        &self,
        request: CandidatePromotionRequest,
    ) -> Result<ProposalView, ProposalError> {
        let proposal_id = StableId::generate(PROPOSAL_ID_PREFIX)?.as_str().to_string();
        let source = self
            .find_source_with_candidate(&request.candidate_id)?
            .ok_or_else(|| ProposalError::CandidateNotFound {
                candidate_id: request.candidate_id.clone(),
            })?;
        let candidate = source
            .source
            .candidate_assertions
            .iter()
            .find(|candidate| candidate.candidate_id == request.candidate_id)
            .cloned()
            .ok_or_else(|| ProposalError::CandidateNotFound {
                candidate_id: request.candidate_id.clone(),
            })?;
        if candidate.lifecycle_status == "suspected_duplicate" {
            return Err(ProposalError::Invalid {
                proposal_id: request.candidate_id.clone(),
                reason: "the candidate is marked suspected_duplicate and must be resolved first"
                    .to_string(),
                issues: Vec::new(),
            });
        }
        if candidate.lifecycle_status == "accepted" {
            return Err(ProposalError::Invalid {
                proposal_id: request.candidate_id.clone(),
                reason: "the candidate is already promoted".to_string(),
                issues: Vec::new(),
            });
        }
        self.store
            .validate_citations(&candidate.citations)
            .map_err(|error| ProposalError::Invalid {
                proposal_id: request.candidate_id.clone(),
                reason: "the candidate evidence does not validate".to_string(),
                issues: vec![ValidationIssue::Invalid(error.to_string())],
            })?;

        let now = Utc::now().to_rfc3339();
        let target = self.resolve_target(&request, &source)?;
        let assertion_id = StableId::generate(ASSERTION_ID_PREFIX)?
            .as_str()
            .to_string();
        let wiki_document = self.wiki_document(&target, &now)?;
        let before_wiki_content =
            read_optional(&wiki_page_path(&self.repository, &target.object_id))?;
        let after_document = document_with_assertion(
            &wiki_document,
            &assertion_id,
            &candidate,
            &source.source.source_id,
            &source.source.title,
            &now,
        );
        let after_wiki_content = render_wiki_page(&after_document);
        let base_commit = git::head_commit(&self.repository)?;

        let target = ProposalTarget {
            assertion_id: Some(assertion_id.clone()),
            candidate_status_before: Some(candidate.lifecycle_status.clone()),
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
            author: request.actor.clone(),
            risk: if target.new_object { "medium" } else { "low" }.to_string(),
            extraction_id: Some(candidate.extraction_record_id.clone()),
            candidate_id: Some(candidate.candidate_id.clone()),
            source_id: Some(source.source.source_id.clone()),
            target: target.clone(),
            affected_ids: vec![target.object_id.clone(), assertion_id.clone()],
            evidence_chunk_ids,
            sensitivity: self.config.sensitivity.default,
            base_commit: base_commit.clone(),
            validation_hash: Some(validation_hash.clone()),
            validation_result: Some("passed".to_string()),
            check_results: Vec::new(),
            approver: None,
            applied_commit_subject: None,
            application: None,
            dispute_target_status: None,
            dispute_outcome: None,
            dispute_synthesis: None,
            dispute_side_a_assertion_id: None,
            dispute_side_b_assertion_id: None,
            dispute_citations: Vec::new(),
            dispute_selected_assertion_id: None,
            dispute_temporal_scope: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let document = ProposalDocument {
            frontmatter,
            reason: request.reason.clone().unwrap_or_else(|| {
                format!(
                    "Promote candidate assertion {} into {}.",
                    candidate.candidate_id, target.object_title
                )
            }),
            evidence: render_evidence(&candidate),
            before: render_before(&target, before_wiki_content.as_deref()),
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
        let mut record = proposal_record_from_document(&document);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        self.store.save_candidate(&candidate_record(
            &candidate,
            &source.source.source_id,
            &candidate.lifecycle_status,
            Some(&proposal_id),
        ))?;
        self.view_of(&document)
    }

    /// Captures one validated direct Markdown edit as a Human Edit Proposal.
    ///
    /// The proposal is the only file that is committed; the edited file stays provisional
    /// in the working tree until the proposal is approved.
    pub fn create_human_edit(
        &self,
        request: HumanEditRequest,
    ) -> Result<ProposalView, ProposalError> {
        let proposal_id = StableId::generate(PROPOSAL_ID_PREFIX)?.as_str().to_string();
        let now = Utc::now().to_rfc3339();
        let target = ProposalTarget {
            object_id: request.object_id.clone(),
            object_title: request.object_title.clone(),
            object_type: request.object_type.clone(),
            file_path: Some(request.file_path.clone()),
            new_object: request.new_object,
            before_sha256: request
                .before_content
                .as_ref()
                .map(|content| sha256_hex(content.as_bytes())),
            source_id: None,
            candidate_status_before: None,
            assertion_id: request
                .affected_ids
                .iter()
                .find(|id| id.starts_with(ASSERTION_ID_PREFIX))
                .cloned(),
        };
        let validation_hash = sha256_hex(request.after_content.as_bytes());
        let mut evidence = format!("- file: `{}`\n", request.file_path);
        evidence.push_str(&format!("- object type: {}\n", request.object_type));
        evidence.push_str(&format!(
            "- affected ids: {}\n",
            request.affected_ids.join(", ")
        ));
        evidence.push_str(&format!(
            "- validation errors: {}\n",
            request.validation.errors.len()
        ));
        for warning in &request.validation.warnings {
            evidence.push_str(&format!(
                "- warning {}: {}\n",
                warning.rule, warning.message
            ));
        }
        let frontmatter = ProposalFrontmatter {
            proposal_id: proposal_id.clone(),
            title: format!("Human edit of {}", request.file_path),
            kind: ProposalKind::HumanEdit,
            status: ProposalStatus::Proposed,
            created_from: "human_edit".to_string(),
            author: request.actor.clone(),
            risk: if request.new_object { "medium" } else { "low" }.to_string(),
            extraction_id: None,
            candidate_id: None,
            source_id: None,
            target: target.clone(),
            affected_ids: request.affected_ids.clone(),
            evidence_chunk_ids: Vec::new(),
            sensitivity: self.config.sensitivity.default,
            base_commit: request.base_commit.clone(),
            validation_hash: Some(validation_hash),
            validation_result: Some("passed".to_string()),
            check_results: Vec::new(),
            approver: None,
            applied_commit_subject: None,
            application: None,
            dispute_target_status: None,
            dispute_outcome: None,
            dispute_synthesis: None,
            dispute_side_a_assertion_id: None,
            dispute_side_b_assertion_id: None,
            dispute_citations: Vec::new(),
            dispute_selected_assertion_id: None,
            dispute_temporal_scope: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let document = ProposalDocument {
            frontmatter,
            reason: request.reason,
            evidence: evidence.trim_end().to_string(),
            before: request
                .before_content
                .unwrap_or_else(|| "(absent)".to_string()),
            after: request.after_content,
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
        let mut record = proposal_record_from_document(&document);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        self.view_of(&document)
    }

    /// Drafts one reviewed dispute between two existing canonical Assertions.
    pub fn create_dispute(
        &self,
        request: DisputeCreationRequest,
    ) -> Result<ProposalView, ProposalError> {
        let proposal_id = StableId::generate(PROPOSAL_ID_PREFIX)?.as_str().to_string();
        let now = Utc::now().to_rfc3339();
        self.validate_dispute_citations(&request.citations)?;
        let (page_a, assertion_a) = self.existing_active_assertion(&request.side_a_assertion_id)?;
        let (page_b, assertion_b) = self.existing_active_assertion(&request.side_b_assertion_id)?;
        if request.side_a_assertion_id == request.side_b_assertion_id {
            return Err(self.dispute_error("dispute sides must be distinct", "pending"));
        }
        self.validate_dispute_pair_is_new(
            &request.side_a_assertion_id,
            &request.side_b_assertion_id,
        )?;
        let normalized_a = normalize_canonical_text(&assertion_a.text);
        let normalized_b = normalize_canonical_text(&assertion_b.text);
        if normalized_a == normalized_b {
            return Err(
                self.dispute_error("dispute sides have duplicate canonical text", "pending")
            );
        }
        let canonical_texts = self.canonical_assertion_texts()?;
        if canonical_texts.contains(&normalized_a)
            && canonical_texts
                .iter()
                .filter(|text| **text == normalized_a)
                .count()
                > 1
        {
            return Err(self.dispute_error("side A has duplicate canonical ownership", "pending"));
        }
        if canonical_texts.contains(&normalized_b)
            && canonical_texts
                .iter()
                .filter(|text| **text == normalized_b)
                .count()
                > 1
        {
            return Err(self.dispute_error("side B has duplicate canonical ownership", "pending"));
        }

        let dispute_id = StableId::generate(DISPUTE_ID_PREFIX)?.as_str().to_string();
        let dispute = DisputePageDocument::new(
            dispute_id.clone(),
            request.title,
            request.side_a_assertion_id.clone(),
            request.side_b_assertion_id.clone(),
            request
                .temporal_scope
                .clone()
                .unwrap_or_else(|| "not time-scoped".to_string()),
            request.citations.clone(),
            self.config.sensitivity.default,
            now.clone(),
        );
        let dispute_with_conflict = DisputePageDocument {
            conflict: format!(
                "- side A: `{}` {}\n- side B: `{}` {}\n",
                assertion_a.assertion_id,
                assertion_a.text,
                assertion_b.assertion_id,
                assertion_b.text
            ),
            evidence: render_citation_evidence(&request.citations),
            ..dispute
        };
        let after_dispute = render_dispute_page(&dispute_with_conflict);
        let target = ProposalTarget {
            object_id: dispute_id.clone(),
            object_title: dispute_with_conflict.frontmatter.title.clone(),
            object_type: "dispute_page".to_string(),
            file_path: Some(relative_path(
                &self.repository,
                &dispute_page_path(&self.repository, &dispute_id),
            )),
            new_object: true,
            before_sha256: None,
            source_id: None,
            candidate_status_before: None,
            assertion_id: None,
        };
        let affected_ids = vec![
            dispute_id.clone(),
            request.side_a_assertion_id.clone(),
            request.side_b_assertion_id.clone(),
        ];
        let mut after_page = page_a.clone();
        set_assertion_status(
            &mut after_page,
            &request.side_a_assertion_id,
            "disputed",
            &now,
        );
        let mut after_wiki_updates =
            vec![(after_page.frontmatter.page_id.clone(), after_page.clone())];
        if page_b.frontmatter.page_id == page_a.frontmatter.page_id {
            set_assertion_status(
                &mut after_page,
                &request.side_b_assertion_id,
                "disputed",
                &now,
            );
            after_wiki_updates[0] = (after_page.frontmatter.page_id.clone(), after_page);
        } else {
            let mut after_page_b = page_b.clone();
            set_assertion_status(
                &mut after_page_b,
                &request.side_b_assertion_id,
                "disputed",
                &now,
            );
            after_wiki_updates.push((after_page_b.frontmatter.page_id.clone(), after_page_b));
        }
        let validation_hash = self.dispute_content_hash(&after_dispute, &after_wiki_updates);
        let frontmatter = ProposalFrontmatter {
            proposal_id: proposal_id.clone(),
            title: format!("Create dispute {dispute_id}"),
            kind: ProposalKind::DisputeCreation,
            status: ProposalStatus::Proposed,
            created_from: "human_review".to_string(),
            author: request.actor,
            risk: "medium".to_string(),
            extraction_id: None,
            candidate_id: None,
            source_id: None,
            target: target.clone(),
            affected_ids,
            evidence_chunk_ids: request
                .citations
                .iter()
                .map(|citation| citation.chunk_id.clone())
                .collect(),
            sensitivity: self.config.sensitivity.default,
            base_commit: git::head_commit(&self.repository)?,
            validation_hash: Some(validation_hash),
            validation_result: Some("passed".to_string()),
            check_results: Vec::new(),
            approver: None,
            applied_commit_subject: None,
            application: None,
            dispute_target_status: None,
            dispute_outcome: None,
            dispute_synthesis: None,
            dispute_side_a_assertion_id: Some(request.side_a_assertion_id.clone()),
            dispute_side_b_assertion_id: Some(request.side_b_assertion_id.clone()),
            dispute_citations: request.citations.clone(),
            dispute_selected_assertion_id: None,
            dispute_temporal_scope: Some(
                request
                    .temporal_scope
                    .clone()
                    .unwrap_or_else(|| "not time-scoped".to_string()),
            ),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let document = ProposalDocument {
            frontmatter,
            reason: request.reason.unwrap_or_else(|| {
                format!(
                    "Review the conflict between {} and {}.",
                    request.side_a_assertion_id, request.side_b_assertion_id
                )
            }),
            evidence: render_citation_evidence(&request.citations),
            before: render_dispute_before(&target, None),
            after: render_dispute_after(&target, &after_dispute),
            validation: render_validation("passed", &[], &now),
            application: render_application_pending(),
        };
        self.write_proposal_only(&proposal_id, &document, &now)
    }

    /// Drafts one reviewed lifecycle transition or resolution for one Dispute.
    pub fn create_dispute_resolution(
        &self,
        request: DisputeResolutionRequest,
    ) -> Result<ProposalView, ProposalError> {
        let proposal_id = StableId::generate(PROPOSAL_ID_PREFIX)?.as_str().to_string();
        let now = Utc::now().to_rfc3339();
        let current = self.existing_dispute(&request.dispute_id)?;
        let outcome = if request.target_status == DisputeTargetStatus::Obsolete {
            Some(DisputeResolutionOutcome::Obsolete)
        } else {
            request.outcome
        };
        self.validate_dispute_transition(
            &current,
            request.target_status,
            outcome,
            request.selected_assertion_id.as_deref(),
        )?;
        let synthesis_id = outcome
            .filter(|outcome| *outcome == DisputeResolutionOutcome::Synthesis)
            .map(|_| StableId::generate(ASSERTION_ID_PREFIX))
            .transpose()?
            .map(|id| id.as_str().to_string());
        let (after_dispute_document, wiki_updates) = self.build_dispute_after(
            &current,
            &request,
            outcome,
            request.target_status,
            synthesis_id.as_deref(),
            &now,
        )?;
        let validation_hash =
            self.dispute_content_hash(&render_dispute_page(&after_dispute_document), &wiki_updates);
        let target = ProposalTarget {
            object_id: request.dispute_id.clone(),
            object_title: current.frontmatter.title.clone(),
            object_type: "dispute_page".to_string(),
            file_path: Some(relative_path(
                &self.repository,
                &dispute_page_path(&self.repository, &request.dispute_id),
            )),
            new_object: false,
            before_sha256: Some(sha256_hex(render_dispute_page(&current).as_bytes())),
            source_id: None,
            candidate_status_before: Some(current.frontmatter.status.clone()),
            assertion_id: synthesis_id.clone(),
        };
        let mut affected_ids = vec![request.dispute_id.clone()];
        affected_ids.extend([
            current.frontmatter.side_a_assertion_id.clone(),
            current.frontmatter.side_b_assertion_id.clone(),
        ]);
        if let Some(assertion_id) = &synthesis_id {
            affected_ids.push(assertion_id.clone());
        }
        let frontmatter = ProposalFrontmatter {
            proposal_id: proposal_id.clone(),
            title: format!("Resolve dispute {}", request.dispute_id),
            kind: ProposalKind::DisputeResolution,
            status: ProposalStatus::Proposed,
            created_from: "human_review".to_string(),
            author: request.actor,
            risk: "medium".to_string(),
            extraction_id: None,
            candidate_id: None,
            source_id: None,
            target: target.clone(),
            affected_ids,
            evidence_chunk_ids: request
                .synthesis
                .as_ref()
                .map(|synthesis| {
                    synthesis
                        .citations
                        .iter()
                        .map(|citation| citation.chunk_id.clone())
                        .collect()
                })
                .unwrap_or_default(),
            sensitivity: current.frontmatter.sensitivity,
            base_commit: git::head_commit(&self.repository)?,
            validation_hash: Some(validation_hash),
            validation_result: Some("passed".to_string()),
            check_results: Vec::new(),
            approver: None,
            applied_commit_subject: None,
            application: None,
            dispute_target_status: Some(request.target_status.as_str().to_string()),
            dispute_outcome: outcome.map(|outcome| outcome.as_str().to_string()),
            dispute_synthesis: request.synthesis.clone(),
            dispute_side_a_assertion_id: Some(current.frontmatter.side_a_assertion_id.clone()),
            dispute_side_b_assertion_id: Some(current.frontmatter.side_b_assertion_id.clone()),
            dispute_citations: current.frontmatter.citations.clone(),
            dispute_selected_assertion_id: request.selected_assertion_id.clone(),
            dispute_temporal_scope: Some(
                request
                    .temporal_scope
                    .clone()
                    .unwrap_or_else(|| current.temporal_scope.clone()),
            ),
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let after_dispute = render_dispute_page(&after_dispute_document);
        let document = ProposalDocument {
            frontmatter,
            reason: request
                .reason
                .unwrap_or_else(|| format!("Review dispute {}.", request.dispute_id)),
            evidence: match &request.synthesis {
                Some(synthesis) => render_citation_evidence(&synthesis.citations),
                None => "- dispute citations: preserved".to_string(),
            },
            before: render_dispute_before(&target, Some(&render_dispute_page(&current))),
            after: render_dispute_after(&target, &after_dispute),
            validation: render_validation("passed", &[], &now),
            application: render_application_pending(),
        };
        self.write_proposal_only(&proposal_id, &document, &now)
    }

    /// Lists the open Human Edit Proposals that target the given file.
    pub fn pending_human_edits(&self, file_path: &str) -> Result<Vec<ProposalView>, ProposalError> {
        let mut views = Vec::new();
        for document in self.list_documents()? {
            if document.frontmatter.kind != ProposalKind::HumanEdit {
                continue;
            }
            if document.frontmatter.status != ProposalStatus::Proposed {
                continue;
            }
            if document.frontmatter.target.file_path.as_deref() != Some(file_path) {
                continue;
            }
            views.push(self.view_of(&document)?);
        }
        Ok(views)
    }

    /// Drafts one promotion proposal for exactly one Candidate Relationship.
    pub fn create_candidate_relationship_promotion(
        &self,
        request: CandidateRelationshipPromotionRequest,
    ) -> Result<ProposalView, ProposalError> {
        let proposal_id = StableId::generate(PROPOSAL_ID_PREFIX)?.as_str().to_string();
        let now = Utc::now().to_rfc3339();
        let validated =
            self.revalidate_relationship_promotion(&request.candidate_relationship_id, None, &now)?;
        let relationship_id = validated.relationship.relationship_id.clone();
        let target = ProposalTarget {
            object_id: relationship_id.clone(),
            object_title: format!(
                "{} → {} ({})",
                validated.candidate.from_page_title,
                validated.candidate.to_page_title,
                validated.candidate.relation_type
            ),
            object_type: "relationship".to_string(),
            file_path: Some(format!("relationships/{relationship_id}.yaml")),
            new_object: true,
            before_sha256: None,
            source_id: Some(validated.source.source.source_id.clone()),
            candidate_status_before: Some(validated.candidate.lifecycle_status.clone()),
            assertion_id: None,
        };
        let evidence_chunk_ids = validated
            .candidate
            .citations
            .iter()
            .map(|citation| citation.chunk_id.clone())
            .collect::<Vec<_>>();
        let affected_ids = vec![
            relationship_id.clone(),
            validated.candidate.candidate_relationship_id.clone(),
            validated.from_object_id.clone(),
            validated.to_object_id.clone(),
        ];
        let validation_hash = relationship_validation_hash(&validated.relationship);
        let frontmatter = ProposalFrontmatter {
            proposal_id: proposal_id.clone(),
            title: format!(
                "Promote candidate relationship {}",
                validated.candidate.candidate_relationship_id
            ),
            kind: ProposalKind::CandidateRelationshipPromotion,
            status: ProposalStatus::Proposed,
            created_from: "extraction".to_string(),
            author: request.actor.clone(),
            risk: "medium".to_string(),
            extraction_id: Some(validated.candidate.extraction_record_id.clone()),
            candidate_id: Some(validated.candidate.candidate_relationship_id.clone()),
            source_id: Some(validated.source.source.source_id.clone()),
            target: target.clone(),
            affected_ids,
            evidence_chunk_ids,
            sensitivity: self.config.sensitivity.default,
            base_commit: git::head_commit(&self.repository)?,
            validation_hash: Some(validation_hash),
            validation_result: Some("passed".to_string()),
            check_results: Vec::new(),
            approver: None,
            applied_commit_subject: None,
            application: None,
            dispute_target_status: None,
            dispute_outcome: None,
            dispute_synthesis: None,
            dispute_side_a_assertion_id: None,
            dispute_side_b_assertion_id: None,
            dispute_citations: Vec::new(),
            dispute_selected_assertion_id: None,
            dispute_temporal_scope: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let document = ProposalDocument {
            frontmatter,
            reason: request.reason.clone().unwrap_or_else(|| {
                format!(
                    "Promote the candidate relationship {} into a governed Relationship Record.",
                    validated.candidate.candidate_relationship_id
                )
            }),
            evidence: render_relationship_evidence(&validated),
            before: render_relationship_before(&validated),
            after: render_relationship_after(&validated)?,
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
        let mut record = proposal_record_from_document(&document);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        self.view_of(&document)
    }

    /// Drafts one promotion proposal for exactly one Candidate Area hint.
    pub fn create_candidate_area_promotion(
        &self,
        request: CandidateAreaPromotionRequest,
    ) -> Result<ProposalView, ProposalError> {
        let proposal_id = StableId::generate(PROPOSAL_ID_PREFIX)?.as_str().to_string();
        let now = Utc::now().to_rfc3339();
        let area_id = match &request.target_area_id {
            Some(area_id) => area_id.clone(),
            None => StableId::generate(AREA_ID_PREFIX)?.as_str().to_string(),
        };
        let area_path = area_page_path(&self.repository, &area_id);
        let before_area_content = read_optional(&area_path)?;
        let expected_before = before_area_content
            .as_ref()
            .map(|content| sha256_hex(content.as_bytes()));
        let validated = self.revalidate_area_promotion(
            &request.candidate_area_id,
            &area_id,
            &now,
            expected_before.as_deref(),
            None,
        )?;
        let target = ProposalTarget {
            object_id: area_id.clone(),
            object_title: validated.hint.title.clone(),
            object_type: "area_page".to_string(),
            file_path: Some(relative_path(&self.repository, &area_path).to_string()),
            new_object: before_area_content.is_none(),
            before_sha256: before_area_content
                .as_ref()
                .map(|content| sha256_hex(content.as_bytes())),
            source_id: Some(validated.source.source.source_id.clone()),
            candidate_status_before: Some(validated.hint.lifecycle_status.clone()),
            assertion_id: None,
        };
        let evidence_chunk_ids = validated
            .hint
            .citations
            .iter()
            .map(|citation| citation.chunk_id.clone())
            .collect::<Vec<_>>();
        let validation_hash = sha256_hex(validated.new_area_content.as_bytes());
        let frontmatter = ProposalFrontmatter {
            proposal_id: proposal_id.clone(),
            title: format!(
                "Promote candidate area {}",
                validated.hint.candidate_area_id
            ),
            kind: ProposalKind::CandidateAreaPromotion,
            status: ProposalStatus::Proposed,
            created_from: "extraction".to_string(),
            author: request.actor,
            risk: if target.new_object { "medium" } else { "low" }.to_string(),
            extraction_id: Some(validated.hint.extraction_record_id.clone()),
            candidate_id: Some(validated.hint.candidate_area_id.clone()),
            source_id: Some(validated.source.source.source_id.clone()),
            target: target.clone(),
            affected_ids: vec![area_id, validated.hint.candidate_area_id.clone()],
            evidence_chunk_ids,
            sensitivity: self.config.sensitivity.default,
            base_commit: git::head_commit(&self.repository)?,
            validation_hash: Some(validation_hash),
            validation_result: Some("passed".to_string()),
            check_results: Vec::new(),
            approver: None,
            applied_commit_subject: None,
            application: None,
            dispute_target_status: None,
            dispute_outcome: None,
            dispute_synthesis: None,
            dispute_side_a_assertion_id: None,
            dispute_side_b_assertion_id: None,
            dispute_citations: Vec::new(),
            dispute_selected_assertion_id: None,
            dispute_temporal_scope: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let document = ProposalDocument {
            frontmatter,
            reason: request.reason.unwrap_or_else(|| {
                format!(
                    "Confirm candidate area {} as a human-approved Area Page.",
                    validated.hint.candidate_area_id
                )
            }),
            evidence: render_area_hint_evidence(&validated.hint),
            before: render_before(&target, before_area_content.as_deref()),
            after: render_after(&target, &validated.new_area_content),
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
        let mut record = proposal_record_from_document(&document);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        self.store.save_candidate(&CandidateRecord {
            candidate_id: validated.hint.candidate_area_id.clone(),
            kind: "area".to_string(),
            source_id: validated.source.source.source_id.clone(),
            extraction_id: validated.hint.extraction_record_id.clone(),
            status: validated.hint.lifecycle_status.clone(),
            proposal_id: Some(proposal_id),
            confidence: validated.hint.confidence,
        })?;
        self.view_of(&document)
    }

    /// Drafts one reviewed Area/Topic assignment for one existing Source or Wiki Page.
    pub fn create_area_assignment(
        &self,
        request: AreaAssignmentRequest,
    ) -> Result<ProposalView, ProposalError> {
        let proposal_id = StableId::generate(PROPOSAL_ID_PREFIX)?.as_str().to_string();
        let now = Utc::now().to_rfc3339();
        let (path, object_type, object_title, before_content, after_content) = self
            .classification_snapshot(
                &request.object_id,
                request.primary_area_id.as_deref(),
                &request.topics,
                &now,
            )?;
        let mut affected_ids = vec![request.object_id.clone()];
        if let Some(area_id) = &request.primary_area_id {
            affected_ids.push(area_id.clone());
        }
        let target = ProposalTarget {
            object_id: request.object_id.clone(),
            object_title,
            object_type,
            file_path: Some(relative_path(&self.repository, &path).to_string()),
            new_object: false,
            before_sha256: Some(sha256_hex(before_content.as_bytes())),
            source_id: request
                .object_id
                .starts_with("src_")
                .then_some(request.object_id.clone()),
            candidate_status_before: None,
            assertion_id: None,
        };
        let validation_hash = sha256_hex(after_content.as_bytes());
        let frontmatter = ProposalFrontmatter {
            proposal_id: proposal_id.clone(),
            title: format!("Assign classification to {}", target.object_id),
            kind: ProposalKind::AreaAssignment,
            status: ProposalStatus::Proposed,
            created_from: "human_review".to_string(),
            author: request.actor,
            risk: "low".to_string(),
            extraction_id: None,
            candidate_id: None,
            source_id: target.source_id.clone(),
            target: target.clone(),
            affected_ids,
            evidence_chunk_ids: Vec::new(),
            sensitivity: self.config.sensitivity.default,
            base_commit: git::head_commit(&self.repository)?,
            validation_hash: Some(validation_hash),
            validation_result: Some("passed".to_string()),
            check_results: Vec::new(),
            approver: None,
            applied_commit_subject: None,
            application: None,
            dispute_target_status: None,
            dispute_outcome: None,
            dispute_synthesis: None,
            dispute_side_a_assertion_id: None,
            dispute_side_b_assertion_id: None,
            dispute_citations: Vec::new(),
            dispute_selected_assertion_id: None,
            dispute_temporal_scope: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        let document = ProposalDocument {
            frontmatter,
            reason: request.reason.unwrap_or_else(|| {
                format!("Review the classification of {}.", target.object_id)
            }),
            evidence: "- classification: Area and Topic frontmatter only\n- stable id: unchanged\n- file path: unchanged".to_string(),
            before: render_before(&target, Some(&before_content)),
            after: render_after(&target, &after_content),
            validation: render_validation("passed", &[], &now),
            application: render_application_pending(),
        };
        let proposal_path = self.proposal_path(&proposal_id);
        std::fs::write(&path, &after_content).map_err(other_error)?;
        std::fs::write(&proposal_path, render_proposal(&document)).map_err(other_error)?;
        git::commit_paths(
            &self.repository,
            &self.config,
            std::slice::from_ref(&proposal_path),
            &format!("chore(proposals): propose {proposal_id}"),
        )?;
        let mut record = proposal_record_from_document(&document);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        self.view_of(&document)
    }

    /// Builds before/after Markdown for a classification-only frontmatter change.
    fn classification_snapshot(
        &self,
        object_id: &str,
        primary_area_id: Option<&str>,
        topics: &[String],
        timestamp: &str,
    ) -> Result<(PathBuf, String, String, String, String), ProposalError> {
        let invalid = |reason: String| ProposalError::Invalid {
            proposal_id: object_id.to_string(),
            reason,
            issues: Vec::new(),
        };
        let mut topic_values = Vec::new();
        for topic in topics {
            let topic = topic.trim();
            if topic.is_empty() {
                return Err(invalid("topic labels cannot be empty".to_string()));
            }
            if !topic_values.contains(&topic.to_string()) {
                topic_values.push(topic.to_string());
            }
        }
        let area_is_valid = match primary_area_id {
            Some(area_id) => list_area_documents(&self.repository)?.iter().any(|area| {
                area.frontmatter.area_id == area_id && area.frontmatter.status == "active"
            }),
            None => true,
        };
        if !area_is_valid {
            return Err(invalid(format!(
                "primary area {primary_area_id:?} is not an active confirmed Area"
            )));
        }

        let source_path = source_path(&self.repository, object_id);
        if let Some(content) = read_optional(&source_path)? {
            let mut document = parse_source_manifest(&content)?;
            document.source.primary_area_id = primary_area_id.map(str::to_string);
            document.source.topics = topic_values;
            document.source.updated_at = timestamp.to_string();
            let after = render_source_page(&document.source);
            return Ok((
                source_path,
                "source_page".to_string(),
                document.source.title,
                content,
                after,
            ));
        }
        let wiki_path = wiki_page_path(&self.repository, object_id);
        if let Some(content) = read_optional(&wiki_path)? {
            let mut document = parse_wiki_page(&content)?;
            document.frontmatter.primary_area = primary_area_id.map(str::to_string);
            document.frontmatter.topics = topic_values;
            document.frontmatter.updated_at = timestamp.to_string();
            let after = render_wiki_page(&document);
            return Ok((
                wiki_path,
                "wiki_page".to_string(),
                document.frontmatter.title,
                content,
                after,
            ));
        }
        Err(invalid(
            "the object is not an existing Source or Wiki Page".to_string(),
        ))
    }

    fn existing_assertion(
        &self,
        assertion_id: &str,
    ) -> Result<(WikiPageDocument, AssertionBlock), ProposalError> {
        for page in self.wiki_pages()? {
            if let Some(assertion) = page.find_assertion(assertion_id) {
                let assertion = assertion.clone();
                return Ok((page, assertion));
            }
        }
        Err(self.dispute_error(
            format!("assertion {assertion_id} does not exist"),
            "pending",
        ))
    }

    fn existing_active_assertion(
        &self,
        assertion_id: &str,
    ) -> Result<(WikiPageDocument, AssertionBlock), ProposalError> {
        let (page, assertion) = self.existing_assertion(assertion_id)?;
        if assertion.status != "active" {
            return Err(self.dispute_error(
                format!(
                    "assertion {assertion_id} is {}, not active",
                    assertion.status
                ),
                "pending",
            ));
        }
        if page.frontmatter.status != "active" {
            return Err(self.dispute_error(
                format!("page {} is not active", page.frontmatter.page_id),
                "pending",
            ));
        }
        Ok((page, assertion))
    }

    fn existing_active_wiki_page(&self, page_id: &str) -> Result<WikiPageDocument, ProposalError> {
        let path = wiki_page_path(&self.repository, page_id);
        let content = read_optional(&path)?.ok_or_else(|| {
            self.dispute_error(format!("page {page_id} does not exist"), "pending")
        })?;
        let page = parse_wiki_page(&content)?;
        if page.frontmatter.status != "active" || page.frontmatter.page_id != page_id {
            return Err(self.dispute_error(
                format!("synthesis target {page_id} is not an active page"),
                "pending",
            ));
        }
        Ok(page)
    }

    fn canonical_assertion_texts(&self) -> Result<Vec<String>, ProposalError> {
        Ok(self
            .wiki_pages()?
            .iter()
            .flat_map(|page| page.assertions.iter())
            .map(|assertion| normalize_canonical_text(&assertion.text))
            .collect())
    }

    fn validate_dispute_citations(
        &self,
        citations: &[CitationReference],
    ) -> Result<(), ProposalError> {
        if citations.is_empty() {
            return Err(self.dispute_error("a dispute requires evidence", "pending"));
        }
        self.store.validate_citations(citations).map_err(|error| {
            self.dispute_error(
                format!("dispute evidence does not validate: {error}"),
                "pending",
            )
        })
    }

    fn validate_dispute_pair_is_new(
        &self,
        side_a: &str,
        side_b: &str,
    ) -> Result<(), ProposalError> {
        for dispute in list_dispute_documents(&self.repository).map_err(ProposalError::Config)? {
            if dispute.contains_pair(side_a, side_b)
                && matches!(dispute.frontmatter.status.as_str(), "open" | "resolving")
            {
                return Err(self.dispute_error(
                    "an open or resolving dispute already covers this pair",
                    "pending",
                ));
            }
        }
        Ok(())
    }

    fn existing_dispute(&self, dispute_id: &str) -> Result<DisputePageDocument, ProposalError> {
        let path = dispute_page_path(&self.repository, dispute_id);
        let content = read_optional(&path)?.ok_or_else(|| {
            self.dispute_error(format!("dispute {dispute_id} does not exist"), "pending")
        })?;
        crate::disputes::parse_dispute_page(&content).map_err(ProposalError::Config)
    }

    fn validate_dispute_transition(
        &self,
        dispute: &DisputePageDocument,
        target_status: DisputeTargetStatus,
        outcome: Option<DisputeResolutionOutcome>,
        selected_assertion_id: Option<&str>,
    ) -> Result<(), ProposalError> {
        if !DISPUTE_STATUSES.contains(&dispute.frontmatter.status.as_str()) {
            return Err(self.dispute_error("current dispute status is invalid", "pending"));
        }
        match (dispute.frontmatter.status.as_str(), target_status) {
            ("open", DisputeTargetStatus::Resolving) => {
                if outcome.is_some() {
                    return Err(self.dispute_error("resolving does not take an outcome", "pending"));
                }
            }
            ("open" | "resolving", DisputeTargetStatus::Resolved) => {
                let Some(outcome) = outcome else {
                    return Err(self.dispute_error("resolution requires an outcome", "pending"));
                };
                if outcome == DisputeResolutionOutcome::Obsolete {
                    return Err(self.dispute_error(
                        "use target status obsolete for resolved_obsolete",
                        "pending",
                    ));
                }
                if matches!(
                    outcome,
                    DisputeResolutionOutcome::For | DisputeResolutionOutcome::Against
                ) && selected_assertion_id.is_none()
                {
                    return Err(self.dispute_error(
                        "for/against resolution requires a selected side",
                        "pending",
                    ));
                }
                if outcome == DisputeResolutionOutcome::Temporal
                    && dispute.temporal_scope.trim().is_empty()
                {
                    return Err(self.dispute_error(
                        "temporal resolution requires a temporal scope",
                        "pending",
                    ));
                }
            }
            ("open" | "resolving", DisputeTargetStatus::Obsolete) => {}
            _ => {
                return Err(self.dispute_error(
                    format!(
                        "dispute status {} cannot transition to {}",
                        dispute.frontmatter.status,
                        target_status.as_str()
                    ),
                    "obsolete",
                ));
            }
        }
        Ok(())
    }

    fn dispute_content_hash(
        &self,
        dispute_content: &str,
        wiki_updates: &[(String, WikiPageDocument)],
    ) -> String {
        let mut hasher = Sha256::new();
        hasher.update(dispute_content.as_bytes());
        let mut updates = wiki_updates.to_vec();
        updates.sort_by(|left, right| left.0.cmp(&right.0));
        for (_, page) in updates {
            hasher.update(render_wiki_page(&page).as_bytes());
        }
        format!("{:x}", hasher.finalize())
    }

    fn dispute_error(&self, reason: impl Into<String>, transition: &str) -> ProposalError {
        ProposalError::Dispute {
            dispute_id: transition.to_string(),
            reason: reason.into(),
        }
    }

    fn dispute_id_error(
        &self,
        dispute_id: &str,
        reason: impl Into<String>,
        transition: &str,
    ) -> ProposalError {
        let _ = transition;
        ProposalError::Dispute {
            dispute_id: dispute_id.to_string(),
            reason: reason.into(),
        }
    }

    fn write_proposal_only(
        &self,
        proposal_id: &str,
        document: &ProposalDocument,
        timestamp: &str,
    ) -> Result<ProposalView, ProposalError> {
        let path = self.proposal_path(proposal_id);
        std::fs::write(&path, render_proposal(document)).map_err(other_error)?;
        git::commit_paths(
            &self.repository,
            &self.config,
            std::slice::from_ref(&path),
            &format!("chore(proposals): propose {proposal_id}"),
        )?;
        let mut record = proposal_record_from_document(document);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        let _ = timestamp;
        self.view_of(document)
    }

    /// Revalidates one Candidate Area hint and builds its post-approval snapshots.
    fn revalidate_area_promotion(
        &self,
        candidate_area_id: &str,
        area_id: &str,
        timestamp: &str,
        expected_before: Option<&str>,
        ignore_proposal_id: Option<&str>,
    ) -> Result<ValidatedAreaPromotion, ProposalError> {
        let (source, hint) = self
            .find_source_with_candidate_area(candidate_area_id)?
            .ok_or_else(|| ProposalError::CandidateArea {
                candidate_area_id: candidate_area_id.to_string(),
                reason: "the candidate area hint does not exist".to_string(),
            })?;
        if hint.lifecycle_status == "accepted" {
            return Err(ProposalError::CandidateArea {
                candidate_area_id: candidate_area_id.to_string(),
                reason: "the candidate area is already promoted".to_string(),
            });
        }
        if hint.lifecycle_status == "rejected" {
            return Err(ProposalError::CandidateArea {
                candidate_area_id: candidate_area_id.to_string(),
                reason: "the candidate area was rejected".to_string(),
            });
        }
        if !PROMOTABLE_CANDIDATE_STATUSES.contains(&hint.lifecycle_status.as_str()) {
            return Err(ProposalError::CandidateArea {
                candidate_area_id: candidate_area_id.to_string(),
                reason: format!(
                    "the candidate area status {} is not promotable",
                    hint.lifecycle_status
                ),
            });
        }
        if !(0.0..=1.0).contains(&hint.confidence) {
            return Err(ProposalError::CandidateArea {
                candidate_area_id: candidate_area_id.to_string(),
                reason: "the candidate area confidence is outside 0.0 to 1.0".to_string(),
            });
        }
        if self.open_area_proposal(candidate_area_id, ignore_proposal_id)? {
            return Err(ProposalError::CandidateArea {
                candidate_area_id: candidate_area_id.to_string(),
                reason: "the candidate area already has an open promotion proposal".to_string(),
            });
        }
        self.store
            .validate_citations(&hint.citations)
            .map_err(|error| ProposalError::CandidateArea {
                candidate_area_id: candidate_area_id.to_string(),
                reason: error.to_string(),
            })?;
        for citation in &hint.citations {
            if citation.chunk_set_id != source.source.chunk_set_id {
                return Err(ProposalError::CandidateArea {
                    candidate_area_id: candidate_area_id.to_string(),
                    reason: format!(
                        "the citation belongs to chunk set {}, not {}",
                        citation.chunk_set_id, source.source.chunk_set_id
                    ),
                });
            }
        }

        let area_path = area_page_path(&self.repository, area_id);
        let current = read_optional(&area_path)?;
        let mut errors = Vec::new();
        if let Some(existing) = &current {
            let document = match parse_area_page(existing) {
                Ok(document) => Some(document),
                Err(error) => {
                    errors.push(ValidationIssue::Invalid(error.to_string()));
                    None
                }
            };
            if let Some(document) = document {
                if document.frontmatter.area_id != area_id {
                    errors.push(ValidationIssue::Invalid(format!(
                        "the target Area Page id is {}, not {area_id}",
                        document.frontmatter.area_id
                    )));
                }
                if (document.matches_name(&hint.title)
                    || hint
                        .aliases
                        .iter()
                        .any(|alias| document.matches_name(alias)))
                    && document.frontmatter.area_id != area_id
                {
                    errors.push(ValidationIssue::Invalid(format!(
                        "the candidate title or alias duplicates Area {}",
                        document.frontmatter.area_id
                    )));
                }
                if document.frontmatter.status != "active" {
                    errors.push(ValidationIssue::Invalid(format!(
                        "target Area lifecycle {} is not active",
                        document.frontmatter.status
                    )));
                }
            }
            let actual_before = sha256_hex(existing.as_bytes());
            if expected_before != Some(actual_before.as_str()) {
                errors.push(ValidationIssue::Ambiguous(
                    "the target Area Page changed after the proposal was drafted".to_string(),
                ));
            }
        } else if expected_before.is_some() {
            errors.push(ValidationIssue::Ambiguous(
                "the target Area Page no longer exists".to_string(),
            ));
        }
        for area in list_area_documents(&self.repository)? {
            if area.frontmatter.area_id == area_id {
                continue;
            }
            if area.matches_name(&hint.title)
                || hint.aliases.iter().any(|alias| area.matches_name(alias))
            {
                errors.push(ValidationIssue::Invalid(format!(
                    "the candidate title or alias duplicates Area {}",
                    area.frontmatter.area_id
                )));
            }
        }
        if hint.title.trim().is_empty() {
            errors.push(ValidationIssue::Invalid(
                "the candidate area title is empty".to_string(),
            ));
        }
        if !errors.is_empty() {
            return Err(self.invalid_document_errors(candidate_area_id, errors));
        }

        let mut area = match current {
            Some(ref content) => parse_area_page(content)?,
            None => AreaPageDocument::new(
                area_id,
                hint.title.trim(),
                hint.aliases.clone(),
                hint.inclusion_criteria.trim(),
                self.config.sensitivity.default,
                timestamp,
            ),
        };
        if !area
            .candidate_lineage
            .iter()
            .any(|entry| entry.candidate_area_id == hint.candidate_area_id)
        {
            area.candidate_lineage.push(crate::areas::AreaLineageEntry {
                candidate_area_id: hint.candidate_area_id.clone(),
                source_id: source.source.source_id.clone(),
                extraction_record_id: hint.extraction_record_id.clone(),
                confidence: hint.confidence,
                promoted_at: timestamp.to_string(),
            });
        }
        area.frontmatter.updated_at = timestamp.to_string();
        area.history.push(format!(
            "confirmed candidate {} from source {}",
            hint.candidate_area_id, source.source.source_id
        ));
        let new_area_content = render_area_page(&area);

        let mut new_source = source.clone();
        new_source.source.updated_at = timestamp.to_string();
        if let Some(hint) = new_source
            .source
            .candidate_area_hints
            .iter_mut()
            .find(|hint| hint.candidate_area_id == candidate_area_id)
        {
            hint.lifecycle_status = "accepted".to_string();
            hint.promoted_area_id = Some(area_id.to_string());
        }
        let new_source_content = render_source_page(&new_source.source);
        Ok(ValidatedAreaPromotion {
            source: new_source,
            hint,
            new_area_content,
            new_source_content,
        })
    }

    fn open_area_proposal(
        &self,
        candidate_area_id: &str,
        ignore_proposal_id: Option<&str>,
    ) -> Result<bool, ProposalError> {
        for document in self.list_documents()? {
            if document.frontmatter.kind == ProposalKind::CandidateAreaPromotion
                && document.frontmatter.status == ProposalStatus::Proposed
                && document.frontmatter.candidate_id.as_deref() == Some(candidate_area_id)
                && document.frontmatter.proposal_id.as_str()
                    != ignore_proposal_id.unwrap_or_default()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn find_source_with_candidate_area(
        &self,
        candidate_area_id: &str,
    ) -> Result<Option<(SourceManifest, CandidateAreaHint)>, ConfigError> {
        for document in self.list_source_documents()? {
            let found = document
                .source
                .candidate_area_hints
                .iter()
                .find(|hint| hint.candidate_area_id == candidate_area_id)
                .cloned();
            if let Some(hint) = found {
                return Ok(Some((document, hint)));
            }
        }
        Ok(None)
    }

    fn invalid_document_errors(
        &self,
        candidate_area_id: &str,
        issues: Vec<ValidationIssue>,
    ) -> ProposalError {
        ProposalError::CandidateArea {
            candidate_area_id: candidate_area_id.to_string(),
            reason: issues
                .iter()
                .map(ValidationIssue::message)
                .collect::<Vec<_>>()
                .join("; "),
        }
    }

    /// Revalidates one Candidate Relationship before it becomes a Relationship Record.
    fn revalidate_relationship_promotion(
        &self,
        candidate_relationship_id: &str,
        relationship_id: Option<&str>,
        timestamp: &str,
    ) -> Result<ValidatedRelationshipPromotion, ProposalError> {
        let (source, candidate) = self
            .find_candidate_relationship(candidate_relationship_id)?
            .ok_or_else(|| ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: "the candidate relationship does not exist".to_string(),
            })?;
        if candidate.lifecycle_status == "accepted" {
            return Err(ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: "the candidate relationship is already promoted".to_string(),
            });
        }
        if candidate.lifecycle_status == "rejected" {
            return Err(ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: "the candidate relationship was rejected and must be resolved first"
                    .to_string(),
            });
        }
        if !PROMOTABLE_RELATIONSHIP_STATUSES.contains(&candidate.lifecycle_status.as_str()) {
            return Err(ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: format!(
                    "the candidate relationship status {} is not promotable",
                    candidate.lifecycle_status
                ),
            });
        }
        let from_page_id =
            candidate
                .from_page_id
                .clone()
                .ok_or_else(|| ProposalError::CandidateRelationship {
                    candidate_relationship_id: candidate_relationship_id.to_string(),
                    reason: format!(
                        "the endpoint {} does not resolve to a known object",
                        candidate.from_page_title
                    ),
                })?;
        let to_page_id =
            candidate
                .to_page_id
                .clone()
                .ok_or_else(|| ProposalError::CandidateRelationship {
                    candidate_relationship_id: candidate_relationship_id.to_string(),
                    reason: format!(
                        "the endpoint {} does not resolve to a known object",
                        candidate.to_page_title
                    ),
                })?;
        let from_kind = self.relationship_kind_of(&from_page_id).ok_or_else(|| {
            ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: format!("the endpoint {from_page_id} does not exist"),
            }
        })?;
        let to_kind = self.relationship_kind_of(&to_page_id).ok_or_else(|| {
            ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: format!("the endpoint {to_page_id} does not exist"),
            }
        })?;
        if from_kind != to_kind {
            return Err(ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: "a relationship has no controlled vocabulary across endpoint kinds"
                    .to_string(),
            });
        }
        if let Err(reason) = validate_relation_type(&from_kind, &candidate.relation_type) {
            return Err(ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: format!(
                    "the candidate relationship uses a relation type outside its vocabulary: {reason}"
                ),
            });
        }
        self.store
            .validate_citations(&candidate.citations)
            .map_err(|error| ProposalError::CandidateRelationship {
                candidate_relationship_id: candidate_relationship_id.to_string(),
                reason: format!("the candidate relationship evidence does not validate: {error}"),
            })?;
        let relationship_id = match relationship_id {
            Some(relationship_id) => relationship_id.to_string(),
            None => StableId::generate(RELATIONSHIP_ID_PREFIX)?
                .as_str()
                .to_string(),
        };
        let relationship = RelationshipRecord {
            api_version: 1,
            relationship_id: relationship_id.clone(),
            kind: from_kind.clone(),
            from_id: from_page_id.clone(),
            to_id: to_page_id.clone(),
            relationship_type: candidate.relation_type.clone(),
            status: "active".to_string(),
            evidence_assertion_ids: Vec::new(),
            confidence: candidate.confidence,
            evidence_chunk_ids: candidate
                .citations
                .iter()
                .map(|citation| citation.chunk_id.clone())
                .collect(),
            created_from_candidate_relationship_id: candidate.candidate_relationship_id.clone(),
            source_id: source.source.source_id.clone(),
            extraction_id: candidate.extraction_record_id.clone(),
            created_at: timestamp.to_string(),
            updated_at: timestamp.to_string(),
        };
        let mut new_source = source.clone();
        if let Some(candidate) = new_source
            .source
            .candidate_relationships
            .iter_mut()
            .find(|candidate| candidate.candidate_relationship_id == *candidate_relationship_id)
        {
            candidate.lifecycle_status = "accepted".to_string();
            candidate.promoted_relationship_id = Some(relationship_id.clone());
        }
        new_source.source.updated_at = timestamp.to_string();
        let new_source_content = render_source_page(&new_source.source);
        Ok(ValidatedRelationshipPromotion {
            source,
            candidate,
            from_object_id: from_page_id,
            from_kind,
            to_object_id: to_page_id,
            to_kind,
            relationship,
            new_source,
            new_source_content,
        })
    }

    /// Finds one Candidate Relationship and the Source that holds it.
    fn find_candidate_relationship(
        &self,
        candidate_relationship_id: &str,
    ) -> Result<Option<(SourceManifest, CandidateRelationship)>, ConfigError> {
        for document in self.list_source_documents()? {
            let found = document
                .source
                .candidate_relationships
                .iter()
                .find(|candidate| candidate.candidate_relationship_id == candidate_relationship_id)
                .cloned();
            if let Some(candidate) = found {
                return Ok(Some((document, candidate)));
            }
        }
        Ok(None)
    }

    /// Resolves the relationship kind of one Stable ID inside the Knowledge Base.
    fn relationship_kind_of(&self, object_id: &str) -> Option<String> {
        if self
            .repository
            .join("wiki")
            .join(format!("{object_id}.md"))
            .exists()
        {
            return Some("wiki".to_string());
        }
        if self
            .repository
            .join("sources")
            .join(format!("{object_id}.md"))
            .exists()
        {
            return Some("source".to_string());
        }
        None
    }

    /// Marks a Human Edit Proposal obsolete because a newer direct edit replaced it.
    pub fn obsolete_human_edit(
        &self,
        proposal_id: &str,
        reason: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let Some(document) = self.read_document(proposal_id)? else {
            return Err(ProposalError::NotFound {
                proposal_id: proposal_id.to_string(),
            });
        };
        let now = Utc::now().to_rfc3339();
        let mut obsolete = document.clone();
        obsolete.frontmatter.status = ProposalStatus::Obsolete;
        obsolete.frontmatter.updated_at = now.clone();
        obsolete.application = render_application(
            "obsolete",
            "local-user",
            &now,
            document.frontmatter.base_commit.as_deref(),
            None,
            Some(reason),
        );
        let path = self.proposal_path(proposal_id);
        std::fs::write(&path, render_proposal(&obsolete)).map_err(other_error)?;
        git::commit_paths(
            &self.repository,
            &self.config,
            std::slice::from_ref(&path),
            &format!("chore(proposals): obsolete {proposal_id}"),
        )?;
        let mut record = proposal_record_from_document(&obsolete);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        Ok(ProposalApplicationOutcome {
            proposal_id: proposal_id.to_string(),
            result: ApplicationResult::Rejected,
            status: ProposalStatus::Obsolete,
            commit: None,
            assertion_id: obsolete.frontmatter.target.assertion_id.clone(),
            object_id: Some(obsolete.frontmatter.target.object_id.clone()),
            candidate_id: None,
            validation_hash: obsolete.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: reason.to_string(),
        })
    }

    /// Revalidates a proposal and applies it as one atomic authoritative change.
    pub async fn approve(
        &self,
        proposal_id: &str,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let _guard = self.apply_lock.lock().await;
        let Some(document) =
            self.read_document(proposal_id)
                .map_err(|error| ProposalError::Invalid {
                    proposal_id: proposal_id.to_string(),
                    reason: "the proposal frontmatter is invalid".to_string(),
                    issues: vec![ValidationIssue::Invalid(error.to_string())],
                })?
        else {
            return Err(ProposalError::NotFound {
                proposal_id: proposal_id.to_string(),
            });
        };
        if document.frontmatter.kind == ProposalKind::HumanEdit {
            return self.approve_human_edit(&document, actor).await;
        }
        if document.frontmatter.kind == ProposalKind::CandidateRelationshipPromotion {
            return self.approve_relationship_promotion(&document, actor).await;
        }
        if document.frontmatter.kind == ProposalKind::CandidateAreaPromotion {
            return self.approve_area_promotion(&document, actor).await;
        }
        if document.frontmatter.kind == ProposalKind::AreaAssignment {
            return self.approve_area_assignment(&document, actor).await;
        }
        if document.frontmatter.kind == ProposalKind::DisputeCreation {
            return self.approve_dispute_creation(&document, actor).await;
        }
        if document.frontmatter.kind == ProposalKind::DisputeResolution {
            return self.approve_dispute_resolution(&document, actor).await;
        }
        if document.frontmatter.kind != ProposalKind::CandidateAssertionPromotion {
            return Err(ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: format!(
                    "proposal kind {} is not supported for approval yet",
                    document.frontmatter.kind.as_str()
                ),
                issues: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Err(ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: "the proposal was already rejected".to_string(),
                issues: Vec::new(),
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
        let Some(document) =
            self.read_document(proposal_id)
                .map_err(|error| ProposalError::Invalid {
                    proposal_id: proposal_id.to_string(),
                    reason: "the proposal frontmatter is invalid".to_string(),
                    issues: vec![ValidationIssue::Invalid(error.to_string())],
                })?
        else {
            return Err(ProposalError::NotFound {
                proposal_id: proposal_id.to_string(),
            });
        };
        if document.frontmatter.status == ProposalStatus::Applied {
            return Err(ProposalError::Invalid {
                proposal_id: proposal_id.to_string(),
                reason: "an applied proposal cannot be rejected".to_string(),
                issues: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Ok(self.rejected_outcome(&document));
        }
        if document.frontmatter.kind == ProposalKind::HumanEdit {
            let file_path = document.frontmatter.target.file_path.clone();
            if let Some(file_path) = file_path {
                crate::edits::restore_from_head(&self.repository, &file_path)?;
            }
        }
        let now = Utc::now().to_rfc3339();
        let mut rejected = document.clone();
        rejected.frontmatter.status = ProposalStatus::Rejected;
        rejected.frontmatter.updated_at = now.clone();
        rejected.frontmatter.application = Some(ProposalApplication {
            result: ApplicationResult::Rejected,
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
        let mut record = proposal_record_from_document(&rejected);
        record.validation_result = Some("passed".to_string());
        self.store.save_proposal(&record)?;
        Ok(self.rejected_outcome(&rejected))
    }

    /// Applies one Human Edit Proposal as one atomic authoritative change.
    async fn approve_human_edit(
        &self,
        document: &ProposalDocument,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let target = &document.frontmatter.target;
        let Some(file_path) = target.file_path.clone() else {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the human edit proposal does not name an edited file".to_string(),
                issues: Vec::new(),
            });
        };
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the proposal was already rejected".to_string(),
                issues: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Applied {
            return self.replay_human_edit(document);
        }

        let absolute = self.repository.join(&file_path);
        let Some(current) = read_optional(&absolute)? else {
            let error = ProposalError::Invalid {
                proposal_id: proposal_id.clone(),
                reason: "the edited file no longer exists".to_string(),
                issues: vec![ValidationIssue::Invalid(
                    "the edited file was removed after the proposal was captured".to_string(),
                )],
            };
            self.record_validation_failure(document, &error)?;
            return Err(error);
        };
        let current_hash = sha256_hex(current.as_bytes());
        if document.frontmatter.validation_hash.as_deref() != Some(current_hash.as_str()) {
            let error = ProposalError::Invalid {
                proposal_id: proposal_id.clone(),
                reason: "the edited file changed after the proposal was captured".to_string(),
                issues: vec![ValidationIssue::Invalid(
                    "the working tree no longer matches the captured edit; reject the proposal and run a new edit scan"
                        .to_string(),
                )],
            };
            self.record_validation_failure(document, &error)?;
            return Err(error);
        }

        let head = git::head_commit(&self.repository)?;
        let head_content = match &head {
            Some(commit) => git::file_at_commit(&self.repository, commit, &file_path)?,
            None => None,
        };
        let before_matches = match (&target.before_sha256, &head_content) {
            (Some(expected), Some(content)) => &sha256_hex(content.as_bytes()) == expected,
            (None, None) => true,
            _ => false,
        };
        if !before_matches {
            let error = ProposalError::Invalid {
                proposal_id: proposal_id.clone(),
                reason: "the authoritative file changed in Git after the proposal was captured"
                    .to_string(),
                issues: vec![ValidationIssue::Ambiguous(
                    "the Git HEAD state no longer matches the captured before-state, so the edit is ambiguous"
                        .to_string(),
                )],
            };
            self.record_validation_failure(document, &error)?;
            return Err(error);
        }

        let validation =
            crate::edits::validate_edit(&self.repository, &self.store, &file_path, &current);
        if !validation.is_valid() {
            let issues = validation
                .errors
                .iter()
                .map(|error| ValidationIssue::Invalid(format!("{}: {}", error.rule, error.message)))
                .collect();
            let error = ProposalError::Invalid {
                proposal_id: proposal_id.clone(),
                reason: "the captured edit no longer passes validation".to_string(),
                issues,
            };
            self.record_validation_failure(document, &error)?;
            return Err(error);
        }

        let now = Utc::now().to_rfc3339();
        let commit_subject = format!("feat(knowledge): apply the human edit of {file_path}");
        let commit_message =
            format!("{commit_subject}\n\nproposal_id: {proposal_id}\napproved_by: {actor}");
        let mut applied = document.clone();
        applied.frontmatter.status = ProposalStatus::Applied;
        applied.frontmatter.updated_at = now.clone();
        applied.frontmatter.approver = Some(actor.to_string());
        applied.frontmatter.applied_commit_subject = Some(commit_subject.clone());
        applied.frontmatter.validation_result = Some("passed".to_string());
        applied.frontmatter.check_results = Vec::new();
        applied.frontmatter.application = Some(ProposalApplication {
            result: ApplicationResult::Applied,
            actor: actor.to_string(),
            at: now.clone(),
            base_commit: head.clone(),
            commit_subject: Some(commit_subject.clone()),
            error: None,
        });
        applied.validation = render_validation("passed", &[], &now);
        applied.application = render_application(
            "applied",
            actor,
            &now,
            head.as_deref(),
            Some(&commit_subject),
            None,
        );

        let proposal_path = self.proposal_path(&proposal_id);
        let original_proposal = read_optional(&proposal_path)?;
        let original_file = read_optional(&absolute)?;
        let write_result = (|| -> Result<(), ConfigError> {
            std::fs::write(&absolute, &current).map_err(other_error)?;
            std::fs::write(&proposal_path, render_proposal(&applied)).map_err(other_error)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            self.restore_files(&[
                (&absolute, original_file.as_deref()),
                (&proposal_path, original_proposal.as_deref()),
            ]);
            return Err(ProposalError::Config(error));
        }

        let commit = match git::commit_paths(
            &self.repository,
            &self.config,
            &[absolute.clone(), proposal_path.clone()],
            &commit_message,
        ) {
            Ok(commit) => commit,
            Err(error) => {
                self.restore_files(&[
                    (&absolute, original_file.as_deref()),
                    (&proposal_path, original_proposal.as_deref()),
                ]);
                return Err(self.record_failure(document, actor, &error.to_string()));
            }
        };

        if self.fault == Some(ApplyFault::AfterCommitBeforeIndex) {
            return Err(ProposalError::Config(other_error(format!(
                "the human edit was committed as {commit} but the derived index update failed; replay the proposal to repair the index"
            ))));
        }

        if let Err(error) = self.rebuild_knowledge_index() {
            return Err(ProposalError::Config(other_error(format!(
                "the human edit was committed as {commit} but the derived index update failed: \
                 {error}; replay the proposal to repair the index"
            ))));
        }
        let mut record = proposal_record_from_document(&applied);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some(ApplicationResult::Applied.as_str().to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        self.store.save_proposal(&record)?;
        self.store.set_proposal_application(&proposal_id, &commit)?;

        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit: Some(commit),
            assertion_id: target.assertion_id.clone(),
            object_id: Some(target.object_id.clone()),
            candidate_id: None,
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the human edit was applied as one authoritative change".to_string(),
        })
    }

    /// Repairs the derived index of an already applied Human Edit Proposal.
    fn replay_human_edit(
        &self,
        document: &ProposalDocument,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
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
        self.rebuild_knowledge_index()?;
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit,
            assertion_id: document.frontmatter.target.assertion_id.clone(),
            object_id: Some(document.frontmatter.target.object_id.clone()),
            candidate_id: None,
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was already applied; the derived index was rebuilt".to_string(),
        })
    }

    /// Rebuilds every derived projection from the authoritative Markdown.
    fn rebuild_knowledge_index(&self) -> Result<(), ProposalError> {
        let index = crate::knowledge_index::KnowledgeIndex::new(
            self.repository.clone(),
            self.store.clone(),
        );
        index.rebuild().map(|_| ()).map_err(ProposalError::Config)
    }

    /// Applies one Candidate Relationship promotion as one atomic authoritative change.
    async fn approve_relationship_promotion(
        &self,
        document: &ProposalDocument,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let Some(candidate_relationship_id) = document.frontmatter.candidate_id.clone() else {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the proposal does not name a candidate relationship".to_string(),
                issues: Vec::new(),
            });
        };
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the proposal was already rejected".to_string(),
                issues: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Applied {
            return self.replay_relationship_promotion(document);
        }

        let now = Utc::now().to_rfc3339();
        let relationship_id = document.frontmatter.target.object_id.clone();
        let validation = match self.revalidate_relationship_promotion(
            &candidate_relationship_id,
            Some(&relationship_id),
            &now,
        ) {
            Ok(validation) => validation,
            Err(error) => {
                self.record_validation_failure(document, &error)?;
                return Err(error);
            }
        };
        let relationship_file = relationship_path(&self.repository, &relationship_id);
        if relationship_file.exists() || self.store.get_relationship(&relationship_id)?.is_some() {
            let error = ProposalError::Invalid {
                proposal_id: proposal_id.clone(),
                reason: "the relationship record already exists".to_string(),
                issues: vec![ValidationIssue::Ambiguous(format!(
                    "the relationship id {relationship_id} is already in use"
                ))],
            };
            self.record_validation_failure(document, &error)?;
            return Err(error);
        }

        let commit_subject = format!(
            "feat(knowledge): promote the relationship {candidate_relationship_id} to {relationship_id}"
        );
        let commit_message =
            format!("{commit_subject}\n\nproposal_id: {proposal_id}\napproved_by: {actor}");
        let mut applied = document.clone();
        applied.frontmatter.status = ProposalStatus::Applied;
        applied.frontmatter.updated_at = now.clone();
        applied.frontmatter.approver = Some(actor.to_string());
        applied.frontmatter.applied_commit_subject = Some(commit_subject.clone());
        applied.frontmatter.validation_result = Some("passed".to_string());
        applied.frontmatter.check_results = Vec::new();
        applied.frontmatter.application = Some(ProposalApplication {
            result: ApplicationResult::Applied,
            actor: actor.to_string(),
            at: now.clone(),
            base_commit: document.frontmatter.base_commit.clone(),
            commit_subject: Some(commit_subject.clone()),
            error: None,
        });
        applied.after = render_relationship_after(&validation)?;
        applied.validation = render_validation("passed", &[], &now);
        applied.application = render_application(
            "applied",
            actor,
            &now,
            document.frontmatter.base_commit.as_deref(),
            Some(&commit_subject),
            None,
        );

        let proposal_path = self.proposal_path(&proposal_id);
        let source_path = source_path(&self.repository, &validation.source.source.source_id);
        let original_relationship = read_optional(&relationship_file)?;
        let original_source = read_optional(&source_path)?;
        let original_proposal = read_optional(&proposal_path)?;
        let write_result = (|| -> Result<(), ConfigError> {
            std::fs::create_dir_all(self.repository.join("relationships")).map_err(other_error)?;
            std::fs::write(
                &relationship_file,
                render_relationship(&validation.relationship)?,
            )
            .map_err(other_error)?;
            std::fs::write(&source_path, &validation.new_source_content).map_err(other_error)?;
            std::fs::write(&proposal_path, render_proposal(&applied)).map_err(other_error)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            self.restore_files(&[
                (&relationship_file, original_relationship.as_deref()),
                (&source_path, original_source.as_deref()),
                (&proposal_path, original_proposal.as_deref()),
            ]);
            return Err(ProposalError::Config(error));
        }

        let paths = vec![
            relationship_file.clone(),
            source_path.clone(),
            proposal_path.clone(),
        ];
        let commit =
            match git::commit_paths(&self.repository, &self.config, &paths, &commit_message) {
                Ok(commit) => commit,
                Err(error) => {
                    self.restore_files(&[
                        (&relationship_file, original_relationship.as_deref()),
                        (&source_path, original_source.as_deref()),
                        (&proposal_path, original_proposal.as_deref()),
                    ]);
                    return Err(self.record_failure(document, actor, &error.to_string()));
                }
            };

        if self.fault == Some(ApplyFault::AfterCommitBeforeIndex) {
            return Err(ProposalError::Config(other_error(format!(
                "the relationship was committed as {commit} but the derived index update failed; replay the proposal to repair the index"
            ))));
        }

        self.store.save_relationship(&validation.relationship)?;
        self.store.save_source(&validation.new_source.source)?;
        self.store
            .upsert_search_document(&crate::knowledge_index::source_search_document(
                &validation.new_source,
            ))?;
        let mut record = proposal_record_from_document(&applied);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some(ApplicationResult::Applied.as_str().to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        self.store.save_proposal(&record)?;
        self.store.set_proposal_application(&proposal_id, &commit)?;

        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit: Some(commit),
            assertion_id: None,
            object_id: Some(relationship_id),
            candidate_id: Some(candidate_relationship_id),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the candidate relationship became one governed Relationship Record"
                .to_string(),
        })
    }

    /// Repairs the derived index of an already applied relationship promotion.
    fn replay_relationship_promotion(
        &self,
        document: &ProposalDocument,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let relationship_id = document.frontmatter.target.object_id.clone();
        let commit = self
            .store
            .get_proposal(&proposal_id)
            .ok()
            .flatten()
            .and_then(|record| record.application_commit);
        for relationship in
            crate::relationships::list_relationship_documents(&self.repository)?.records
        {
            if relationship.relationship_id == relationship_id {
                self.store.save_relationship(&relationship)?;
            }
        }
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit,
            assertion_id: None,
            object_id: Some(relationship_id),
            candidate_id: document.frontmatter.candidate_id.clone(),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was already applied; the derived index was repaired".to_string(),
        })
    }

    /// Applies one Candidate Area promotion as one atomic authoritative change.
    async fn approve_area_promotion(
        &self,
        document: &ProposalDocument,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let Some(candidate_area_id) = document.frontmatter.candidate_id.clone() else {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the proposal does not name a candidate area".to_string(),
                issues: Vec::new(),
            });
        };
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the proposal was already rejected".to_string(),
                issues: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Applied {
            return self.replay_area_promotion(document);
        }

        let now = Utc::now().to_rfc3339();
        let area_id = document.frontmatter.target.object_id.clone();
        let validation = match self.revalidate_area_promotion(
            &candidate_area_id,
            &area_id,
            &now,
            document.frontmatter.target.before_sha256.as_deref(),
            Some(&proposal_id),
        ) {
            Ok(validation) => validation,
            Err(error) => {
                self.record_validation_failure(document, &error)?;
                return Err(error);
            }
        };
        let commit_subject =
            format!("feat(knowledge): promote the candidate area {candidate_area_id} to {area_id}");
        let commit_message =
            format!("{commit_subject}\n\nproposal_id: {proposal_id}\napproved_by: {actor}");
        let mut applied = document.clone();
        applied.frontmatter.status = ProposalStatus::Applied;
        applied.frontmatter.updated_at = now.clone();
        applied.frontmatter.approver = Some(actor.to_string());
        applied.frontmatter.applied_commit_subject = Some(commit_subject.clone());
        applied.frontmatter.validation_result = Some("passed".to_string());
        applied.frontmatter.check_results = Vec::new();
        applied.frontmatter.application = Some(ProposalApplication {
            result: ApplicationResult::Applied,
            actor: actor.to_string(),
            at: now.clone(),
            base_commit: document.frontmatter.base_commit.clone(),
            commit_subject: Some(commit_subject.clone()),
            error: None,
        });
        applied.after = render_after(&document.frontmatter.target, &validation.new_area_content);
        applied.validation = render_validation("passed", &[], &now);
        applied.application = render_application(
            "applied",
            actor,
            &now,
            document.frontmatter.base_commit.as_deref(),
            Some(&commit_subject),
            None,
        );

        let proposal_path = self.proposal_path(&proposal_id);
        let area_path = area_page_path(&self.repository, &area_id);
        let source_path = source_path(&self.repository, &validation.source.source.source_id);
        let original_area = read_optional(&area_path)?;
        let original_source = read_optional(&source_path)?;
        let original_proposal = read_optional(&proposal_path)?;
        let write_result = (|| -> Result<(), ConfigError> {
            std::fs::create_dir_all(self.repository.join("areas")).map_err(other_error)?;
            std::fs::write(&area_path, &validation.new_area_content).map_err(other_error)?;
            std::fs::write(&source_path, &validation.new_source_content).map_err(other_error)?;
            std::fs::write(&proposal_path, render_proposal(&applied)).map_err(other_error)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            self.restore_files(&[
                (&area_path, original_area.as_deref()),
                (&source_path, original_source.as_deref()),
                (&proposal_path, original_proposal.as_deref()),
            ]);
            return Err(ProposalError::Config(error));
        }

        let paths = vec![
            area_path.clone(),
            source_path.clone(),
            proposal_path.clone(),
        ];
        let commit =
            match git::commit_paths(&self.repository, &self.config, &paths, &commit_message) {
                Ok(commit) => commit,
                Err(error) => {
                    self.restore_files(&[
                        (&area_path, original_area.as_deref()),
                        (&source_path, original_source.as_deref()),
                        (&proposal_path, original_proposal.as_deref()),
                    ]);
                    return Err(self.record_failure(document, actor, &error.to_string()));
                }
            };

        if self.fault == Some(ApplyFault::AfterCommitBeforeIndex) {
            return Err(ProposalError::Config(other_error(format!(
                "the area was committed as {commit} but the derived index update failed; replay the proposal to repair the index"
            ))));
        }

        self.store.save_source(&validation.source.source)?;
        self.store.save_candidate(&CandidateRecord {
            candidate_id: validation.hint.candidate_area_id.clone(),
            kind: "area".to_string(),
            source_id: validation.source.source.source_id.clone(),
            extraction_id: validation.hint.extraction_record_id.clone(),
            status: "accepted".to_string(),
            proposal_id: Some(proposal_id.clone()),
            confidence: validation.hint.confidence,
        })?;
        self.rebuild_knowledge_index()?;
        let mut record = proposal_record_from_document(&applied);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some(ApplicationResult::Applied.as_str().to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        self.store.save_proposal(&record)?;
        self.store.set_proposal_application(&proposal_id, &commit)?;

        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit: Some(commit),
            assertion_id: None,
            object_id: Some(area_id),
            candidate_id: Some(candidate_area_id),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the candidate area became one human-confirmed Area Page".to_string(),
        })
    }

    /// Repairs the derived index of an already applied area promotion.
    fn replay_area_promotion(
        &self,
        document: &ProposalDocument,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let area_id = document.frontmatter.target.object_id.clone();
        let candidate_area_id = document
            .frontmatter
            .candidate_id
            .clone()
            .unwrap_or_default();
        let commit = self
            .store
            .get_proposal(&proposal_id)
            .ok()
            .flatten()
            .and_then(|record| record.application_commit);
        if let Some(source_hint) = self.find_source_with_candidate_area(&candidate_area_id)? {
            self.store.save_source(&source_hint.0.source)?;
            self.store.save_candidate(&CandidateRecord {
                candidate_id: source_hint.1.candidate_area_id,
                kind: "area".to_string(),
                source_id: source_hint.0.source.source_id,
                extraction_id: source_hint.1.extraction_record_id,
                status: source_hint.1.lifecycle_status,
                proposal_id: Some(proposal_id.clone()),
                confidence: source_hint.1.confidence,
            })?;
        }
        self.rebuild_knowledge_index()?;
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit,
            assertion_id: None,
            object_id: Some(area_id),
            candidate_id: document.frontmatter.candidate_id.clone(),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was already applied; the derived index was rebuilt".to_string(),
        })
    }

    /// Applies one classification assignment without moving the object.
    async fn approve_area_assignment(
        &self,
        document: &ProposalDocument,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the proposal was already rejected".to_string(),
                issues: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Applied {
            return self.replay_area_assignment(document);
        }
        let target = &document.frontmatter.target;
        let Some(file_path) = target.file_path.clone() else {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the assignment proposal does not name a file".to_string(),
                issues: Vec::new(),
            });
        };
        let absolute = self.repository.join(&file_path);
        let Some(after_content) = read_optional(&absolute)? else {
            let error = ProposalError::Invalid {
                proposal_id: proposal_id.clone(),
                reason: "the object no longer exists".to_string(),
                issues: vec![ValidationIssue::Ambiguous(
                    "the assigned object was removed after drafting".to_string(),
                )],
            };
            self.record_validation_failure(document, &error)?;
            return Err(error);
        };
        let current_hash = sha256_hex(after_content.as_bytes());
        if document.frontmatter.validation_hash.as_deref() != Some(current_hash.as_str()) {
            let error = ProposalError::Invalid {
                proposal_id: proposal_id.clone(),
                reason: "the object classification changed after drafting".to_string(),
                issues: vec![ValidationIssue::Ambiguous(
                    "the working tree no longer matches the captured classification".to_string(),
                )],
            };
            self.record_validation_failure(document, &error)?;
            return Err(error);
        }
        let head = git::head_commit(&self.repository)?;
        let head_content =
            git::file_at_commit(&self.repository, head.as_deref().unwrap_or(""), &file_path)?;
        let before_matches = match (&target.before_sha256, &head_content) {
            (Some(expected), Some(content)) => &sha256_hex(content.as_bytes()) == expected,
            (None, None) => true,
            _ => false,
        };
        if !before_matches {
            let error = ProposalError::Invalid {
                proposal_id: proposal_id.clone(),
                reason: "Git HEAD no longer matches the captured before state".to_string(),
                issues: vec![ValidationIssue::Ambiguous(
                    "the authoritative object changed after the proposal was drafted".to_string(),
                )],
            };
            self.record_validation_failure(document, &error)?;
            return Err(error);
        }
        self.validate_classification_content(&file_path, &after_content)?;

        let now = Utc::now().to_rfc3339();
        let commit_subject = format!(
            "feat(knowledge): assign the classification of {}",
            target.object_id
        );
        let commit_message =
            format!("{commit_subject}\n\nproposal_id: {proposal_id}\napproved_by: {actor}");
        let mut applied = document.clone();
        applied.frontmatter.status = ProposalStatus::Applied;
        applied.frontmatter.updated_at = now.clone();
        applied.frontmatter.approver = Some(actor.to_string());
        applied.frontmatter.applied_commit_subject = Some(commit_subject.clone());
        applied.frontmatter.validation_result = Some("passed".to_string());
        applied.frontmatter.check_results = Vec::new();
        applied.frontmatter.application = Some(ProposalApplication {
            result: ApplicationResult::Applied,
            actor: actor.to_string(),
            at: now.clone(),
            base_commit: head,
            commit_subject: Some(commit_subject.clone()),
            error: None,
        });
        applied.validation = render_validation("passed", &[], &now);
        applied.application = render_application(
            "applied",
            actor,
            &now,
            document.frontmatter.base_commit.as_deref(),
            Some(&commit_subject),
            None,
        );
        let proposal_path = self.proposal_path(&proposal_id);
        let original_file = read_optional(&absolute)?;
        let original_proposal = read_optional(&proposal_path)?;
        let write_result = (|| -> Result<(), ConfigError> {
            std::fs::write(&absolute, &after_content).map_err(other_error)?;
            std::fs::write(&proposal_path, render_proposal(&applied)).map_err(other_error)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            self.restore_files(&[
                (&absolute, original_file.as_deref()),
                (&proposal_path, original_proposal.as_deref()),
            ]);
            return Err(ProposalError::Config(error));
        }
        let commit = match git::commit_paths(
            &self.repository,
            &self.config,
            &[absolute.clone(), proposal_path.clone()],
            &commit_message,
        ) {
            Ok(commit) => commit,
            Err(error) => {
                self.restore_files(&[
                    (&absolute, original_file.as_deref()),
                    (&proposal_path, original_proposal.as_deref()),
                ]);
                return Err(self.record_failure(document, actor, &error.to_string()));
            }
        };
        self.rebuild_knowledge_index()?;
        let mut record = proposal_record_from_document(&applied);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some(ApplicationResult::Applied.as_str().to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        self.store.save_proposal(&record)?;
        self.store.set_proposal_application(&proposal_id, &commit)?;
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit: Some(commit),
            assertion_id: None,
            object_id: Some(target.object_id.clone()),
            candidate_id: None,
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the classification was applied without moving the object".to_string(),
        })
    }

    fn replay_area_assignment(
        &self,
        document: &ProposalDocument,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let commit = self
            .store
            .get_proposal(&proposal_id)
            .ok()
            .flatten()
            .and_then(|record| record.application_commit);
        self.rebuild_knowledge_index()?;
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit,
            assertion_id: None,
            object_id: Some(document.frontmatter.target.object_id.clone()),
            candidate_id: None,
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was already applied; the derived index was rebuilt".to_string(),
        })
    }

    async fn approve_dispute_creation(
        &self,
        document: &ProposalDocument,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the proposal was already rejected".to_string(),
                issues: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Applied {
            return self.replay_dispute(document);
        }
        let side_a = document
            .frontmatter
            .dispute_side_a_assertion_id
            .clone()
            .unwrap_or_default();
        let side_b = document
            .frontmatter
            .dispute_side_b_assertion_id
            .clone()
            .unwrap_or_default();
        self.validate_dispute_citations(&document.frontmatter.dispute_citations)?;
        let (page_a, assertion_a) = self.existing_active_assertion(&side_a)?;
        let (page_b, assertion_b) = self.existing_active_assertion(&side_b)?;
        self.validate_dispute_pair_is_new(&side_a, &side_b)?;
        let dispute_id = document.frontmatter.target.object_id.clone();
        if dispute_page_path(&self.repository, &dispute_id).exists() {
            return Err(self.dispute_id_error(
                &dispute_id,
                "the dispute already exists",
                "obsolete",
            ));
        }
        let mut dispute = DisputePageDocument::new(
            dispute_id.clone(),
            document.frontmatter.target.object_title.clone(),
            side_a.clone(),
            side_b.clone(),
            document
                .frontmatter
                .dispute_temporal_scope
                .as_deref()
                .unwrap_or("not time-scoped"),
            document.frontmatter.dispute_citations.clone(),
            document.frontmatter.sensitivity,
            document.frontmatter.created_at.clone(),
        );
        dispute.conflict = format!(
            "- side A: `{}` {}\n- side B: `{}` {}\n",
            assertion_a.assertion_id, assertion_a.text, assertion_b.assertion_id, assertion_b.text
        );
        dispute.evidence = render_citation_evidence(&document.frontmatter.dispute_citations);
        let now = document.frontmatter.created_at.clone();
        let mut after_page = page_a.clone();
        set_assertion_status(&mut after_page, &side_a, "disputed", &now);
        let mut updates = vec![(after_page.frontmatter.page_id.clone(), after_page.clone())];
        if page_b.frontmatter.page_id == page_a.frontmatter.page_id {
            set_assertion_status(&mut after_page, &side_b, "disputed", &now);
            updates[0] = (after_page.frontmatter.page_id.clone(), after_page);
        } else {
            let mut after_page_b = page_b.clone();
            set_assertion_status(&mut after_page_b, &side_b, "disputed", &now);
            updates.push((after_page_b.frontmatter.page_id.clone(), after_page_b));
        }
        let after = render_dispute_page(&dispute);
        self.apply_dispute_snapshot(document, actor, &dispute, &updates, &after, None)
            .await
    }

    async fn approve_dispute_resolution(
        &self,
        document: &ProposalDocument,
        actor: &str,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        if document.frontmatter.status == ProposalStatus::Rejected {
            return Err(ProposalError::Invalid {
                proposal_id,
                reason: "the proposal was already rejected".to_string(),
                issues: Vec::new(),
            });
        }
        if document.frontmatter.status == ProposalStatus::Applied {
            return self.replay_dispute(document);
        }
        let current = self.existing_dispute(&document.frontmatter.target.object_id)?;
        let target_status = document
            .frontmatter
            .dispute_target_status
            .as_deref()
            .and_then(parse_dispute_status)
            .ok_or_else(|| {
                self.dispute_id_error(
                    &document.frontmatter.target.object_id,
                    "the proposal has no dispute target status",
                    "pending",
                )
            })?;
        let outcome = document
            .frontmatter
            .dispute_outcome
            .as_deref()
            .and_then(parse_dispute_outcome);
        let request = DisputeResolutionRequest {
            dispute_id: document.frontmatter.target.object_id.clone(),
            target_status,
            outcome,
            selected_assertion_id: document.frontmatter.dispute_selected_assertion_id.clone(),
            temporal_scope: Some(
                document
                    .frontmatter
                    .dispute_temporal_scope
                    .clone()
                    .unwrap_or_else(|| current.temporal_scope.clone()),
            ),
            synthesis: document.frontmatter.dispute_synthesis.clone(),
            reason: None,
            actor: actor.to_string(),
        };
        let derived_outcome = if target_status == DisputeTargetStatus::Obsolete {
            Some(DisputeResolutionOutcome::Obsolete)
        } else {
            outcome
        };
        self.validate_dispute_transition(
            &current,
            target_status,
            derived_outcome,
            document
                .frontmatter
                .dispute_selected_assertion_id
                .as_deref(),
        )?;
        let (dispute, updates) = self.build_dispute_after(
            &current,
            &request,
            derived_outcome,
            target_status,
            document.frontmatter.target.assertion_id.as_deref(),
            document.frontmatter.created_at.as_str(),
        )?;
        let after = render_dispute_page(&dispute);
        if document.frontmatter.validation_hash.as_deref()
            != Some(self.dispute_content_hash(&after, &updates).as_str())
        {
            return Err(self.dispute_id_error(
                &document.frontmatter.target.object_id,
                "the dispute snapshot no longer matches current authority",
                "obsolete",
            ));
        }
        self.apply_dispute_snapshot(document, actor, &dispute, &updates, &after, None)
            .await
    }

    fn build_dispute_after(
        &self,
        current: &DisputePageDocument,
        request: &DisputeResolutionRequest,
        outcome: Option<DisputeResolutionOutcome>,
        target_status: DisputeTargetStatus,
        synthesis_id: Option<&str>,
        timestamp: &str,
    ) -> Result<(DisputePageDocument, Vec<(String, WikiPageDocument)>), ProposalError> {
        let now = timestamp.to_string();
        let mut dispute = current.clone();
        dispute.frontmatter.status = target_status.as_str().to_string();
        dispute.frontmatter.resolution = outcome.map(|outcome| outcome.as_str().to_string());
        dispute.frontmatter.selected_assertion_id = request.selected_assertion_id.clone();
        dispute.frontmatter.updated_at = now.clone();
        if let Some(scope) = &request.temporal_scope {
            dispute.temporal_scope = scope.clone();
        }
        dispute
            .history
            .push(format!("{}: {}", target_status.as_str(), now));
        let mut updates = Vec::new();
        for side in [
            &current.frontmatter.side_a_assertion_id,
            &current.frontmatter.side_b_assertion_id,
        ] {
            let (page, assertion) = self.existing_assertion(side)?;
            let status =
                resolution_status(side, outcome, &request.selected_assertion_id, &assertion);
            let existing_page_index = updates
                .iter()
                .position(|(page_id, _)| page_id == &page.frontmatter.page_id);
            if let Some(index) = existing_page_index {
                set_assertion_status(&mut updates[index].1, side, &status, &now);
            } else {
                let (mut page, _) = self.existing_assertion(side)?;
                set_assertion_status(&mut page, side, &status, &now);
                updates.push((page.frontmatter.page_id.clone(), page));
            }
        }
        if let Some(synthesis) = &request.synthesis {
            if outcome != Some(DisputeResolutionOutcome::Synthesis) {
                return Err(self.dispute_id_error(
                    &current.frontmatter.dispute_id,
                    "synthesis input requires resolved_synthesis",
                    "pending",
                ));
            }
            self.validate_dispute_citations(&synthesis.citations)?;
            let normalized = normalize_canonical_text(&synthesis.text);
            if self
                .canonical_assertion_texts()?
                .iter()
                .any(|text| **text == normalized)
            {
                return Err(self.dispute_id_error(
                    &current.frontmatter.dispute_id,
                    "synthesis text duplicates canonical ownership",
                    "pending",
                ));
            }
            let existing_page_index = updates
                .iter()
                .position(|(page_id, _)| page_id == &synthesis.target_page_id);
            let mut page = if let Some(index) = existing_page_index {
                updates[index].1.clone()
            } else {
                self.existing_active_wiki_page(&synthesis.target_page_id)?
            };
            let Some(assertion_id) = synthesis_id else {
                return Err(self.dispute_id_error(
                    &current.frontmatter.dispute_id,
                    "the proposal does not name the synthesis assertion",
                    "pending",
                ));
            };
            page.frontmatter.updated_at = now.clone();
            page.assertions.push(AssertionBlock {
                assertion_id: assertion_id.to_string(),
                label: assertion_label(&synthesis.text),
                text: synthesis.text.clone(),
                candidate_id: None,
                source_id: None,
                status: "active".to_string(),
                evidence_chunk_ids: synthesis
                    .citations
                    .iter()
                    .map(|citation| citation.chunk_id.clone())
                    .collect(),
            });
            if let Some(index) = existing_page_index {
                updates[index] = (page.frontmatter.page_id.clone(), page);
            } else {
                updates.push((page.frontmatter.page_id.clone(), page));
            }
        }
        Ok((dispute, updates))
    }

    async fn apply_dispute_snapshot(
        &self,
        document: &ProposalDocument,
        actor: &str,
        _dispute: &DisputePageDocument,
        updates: &[(String, WikiPageDocument)],
        dispute_content: &str,
        _synthesis_id: Option<&str>,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let now = Utc::now().to_rfc3339();
        let commit_subject = format!(
            "feat(disputes): apply {}",
            document.frontmatter.target.object_id
        );
        let commit_message =
            format!("{commit_subject}\n\nproposal_id: {proposal_id}\napproved_by: {actor}");
        let mut applied = document.clone();
        applied.frontmatter.status = ProposalStatus::Applied;
        applied.frontmatter.updated_at = now.clone();
        applied.frontmatter.approver = Some(actor.to_string());
        applied.frontmatter.applied_commit_subject = Some(commit_subject.clone());
        applied.frontmatter.validation_result = Some("passed".to_string());
        applied.frontmatter.check_results = Vec::new();
        applied.frontmatter.application = Some(ProposalApplication {
            result: ApplicationResult::Applied,
            actor: actor.to_string(),
            at: now.clone(),
            base_commit: document.frontmatter.base_commit.clone(),
            commit_subject: Some(commit_subject.clone()),
            error: None,
        });
        applied.validation = render_validation("passed", &[], &now);
        applied.application = render_application(
            "applied",
            actor,
            &now,
            document.frontmatter.base_commit.as_deref(),
            Some(&commit_subject),
            None,
        );

        let dispute_path =
            dispute_page_path(&self.repository, &document.frontmatter.target.object_id);
        let proposal_path = self.proposal_path(&proposal_id);
        let mut absolute_updates = Vec::new();
        for (page_id, _) in updates {
            absolute_updates.push(wiki_page_path(&self.repository, page_id));
        }
        let mut originals = Vec::new();
        for path in &absolute_updates {
            originals.push(read_optional(path)?);
        }
        let original_dispute = read_optional(&dispute_path)?;
        let original_proposal = read_optional(&proposal_path)?;
        let write_result = (|| -> Result<(), ConfigError> {
            if let Some(parent) = dispute_path.parent() {
                std::fs::create_dir_all(parent).map_err(other_error)?;
            }
            std::fs::write(&dispute_path, dispute_content).map_err(other_error)?;
            for ((_, page), path) in updates.iter().zip(&absolute_updates) {
                std::fs::write(path, render_wiki_page(page)).map_err(other_error)?;
            }
            std::fs::write(&proposal_path, render_proposal(&applied)).map_err(other_error)?;
            Ok(())
        })();
        if let Err(error) = write_result {
            let mut restore = Vec::new();
            for (index, path) in absolute_updates.iter().enumerate() {
                restore.push((
                    path,
                    originals
                        .get(index)
                        .and_then(|original| original.as_deref()),
                ));
            }
            restore.push((&dispute_path, original_dispute.as_deref()));
            restore.push((&proposal_path, original_proposal.as_deref()));
            self.restore_files(&restore);
            return Err(ProposalError::Config(error));
        }
        let mut paths = absolute_updates.clone();
        paths.push(dispute_path.clone());
        paths.push(proposal_path.clone());
        let commit =
            match git::commit_paths(&self.repository, &self.config, &paths, &commit_message) {
                Ok(commit) => commit,
                Err(error) => {
                    let mut restore = Vec::new();
                    for (index, path) in absolute_updates.iter().enumerate() {
                        restore.push((
                            path,
                            originals
                                .get(index)
                                .and_then(|original| original.as_deref()),
                        ));
                    }
                    restore.push((&dispute_path, original_dispute.as_deref()));
                    restore.push((&proposal_path, original_proposal.as_deref()));
                    self.restore_files(&restore);
                    return Err(self.record_failure(document, actor, &error.to_string()));
                }
            };
        if self.fault == Some(ApplyFault::AfterCommitBeforeIndex) {
            return Err(ProposalError::Config(other_error(format!(
                "the dispute was committed as {commit} but the derived index update failed; replay the proposal to repair the index"
            ))));
        }
        self.rebuild_knowledge_index()?;
        let mut record = proposal_record_from_document(&applied);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some(ApplicationResult::Applied.as_str().to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        self.store.save_proposal(&record)?;
        self.store.set_proposal_application(&proposal_id, &commit)?;
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit: Some(commit),
            assertion_id: document.frontmatter.target.assertion_id.clone(),
            object_id: Some(document.frontmatter.target.object_id.clone()),
            candidate_id: None,
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the dispute was applied as one authoritative change".to_string(),
        })
    }

    fn replay_dispute(
        &self,
        document: &ProposalDocument,
    ) -> Result<ProposalApplicationOutcome, ProposalError> {
        let proposal_id = document.frontmatter.proposal_id.clone();
        let commit = self
            .store
            .get_proposal(&proposal_id)
            .ok()
            .flatten()
            .and_then(|record| record.application_commit);
        self.rebuild_knowledge_index()?;
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit,
            assertion_id: document.frontmatter.target.assertion_id.clone(),
            object_id: Some(document.frontmatter.target.object_id.clone()),
            candidate_id: None,
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was already applied; the derived index was rebuilt".to_string(),
        })
    }

    fn validate_classification_content(
        &self,
        file_path: &str,
        content: &str,
    ) -> Result<(), ProposalError> {
        let (primary_area_id, topics) = if file_path.starts_with("sources/") {
            let manifest = parse_source_manifest(content).map_err(ProposalError::Config)?;
            (manifest.source.primary_area_id, manifest.source.topics)
        } else {
            let page = parse_wiki_page(content).map_err(ProposalError::Config)?;
            (page.frontmatter.primary_area, page.frontmatter.topics)
        };
        if let Some(area_id) = primary_area_id
            && !list_area_documents(&self.repository)?.iter().any(|area| {
                area.frontmatter.area_id == area_id && area.frontmatter.status == "active"
            })
        {
            return Err(ProposalError::Invalid {
                proposal_id: file_path.to_string(),
                reason: format!("assigned area {area_id} is not active"),
                issues: Vec::new(),
            });
        }
        if topics.iter().any(|topic| topic.trim().is_empty()) {
            return Err(ProposalError::Invalid {
                proposal_id: file_path.to_string(),
                reason: "assigned topic labels cannot be empty".to_string(),
                issues: Vec::new(),
            });
        }
        Ok(())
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
            document
                .frontmatter
                .target
                .assertion_id
                .clone()
                .unwrap_or_default()
        );
        let commit_message = format!(
            "{commit_subject}\n\nproposal_id: {}\napproved_by: {actor}",
            document.frontmatter.proposal_id
        );
        let mut applied = document.clone();
        applied.frontmatter.status = ProposalStatus::Applied;
        applied.frontmatter.updated_at = now.clone();
        applied.frontmatter.approver = Some(actor.to_string());
        applied.frontmatter.applied_commit_subject = Some(commit_subject.clone());
        applied.frontmatter.validation_result = Some("passed".to_string());
        applied.frontmatter.check_results = Vec::new();
        applied.after = render_after(&document.frontmatter.target, &validation.new_wiki_content);
        applied.frontmatter.application = Some(ProposalApplication {
            result: ApplicationResult::Applied,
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
        let wiki_path = wiki_page_path(&self.repository, &document.frontmatter.target.object_id);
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

        let paths = vec![
            wiki_path.clone(),
            source_path.clone(),
            proposal_path.clone(),
        ];
        let commit =
            match git::commit_paths(&self.repository, &self.config, &paths, &commit_message) {
                Ok(commit) => commit,
                Err(error) => {
                    self.restore_files(&restore);
                    return Err(self.record_failure(document, actor, &error.to_string()));
                }
            };

        if self.fault == Some(ApplyFault::AfterCommitBeforeIndex) {
            return Err(ProposalError::Config(other_error(format!(
                "the promotion was committed as {commit} but the derived index update failed; replay the proposal to repair the index"
            ))));
        }

        self.project_application(document, validation, &commit, actor)?;
        Ok(ProposalApplicationOutcome {
            proposal_id,
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit: Some(commit),
            assertion_id: document.frontmatter.target.assertion_id.clone(),
            object_id: Some(document.frontmatter.target.object_id.clone()),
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
            assertion_id: target.assertion_id.clone().unwrap_or_default(),
            page_id: target.object_id.clone(),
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
        self.store.save_object(&wiki_page_record(
            &validation.wiki_document,
            &validation.new_wiki_content,
            &self.repository,
        ))?;
        self.store.save_object(&assertion_record(
            &validation.assertion,
            &validation.wiki_document,
            &self.repository,
        ))?;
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
        self.index_search_documents(validation)?;
        let mut record = proposal_record_from_document(document);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some(ApplicationResult::Applied.as_str().to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        self.store.save_proposal(&record)?;
        self.store
            .set_proposal_application(&document.frontmatter.proposal_id, commit)?;
        Ok(())
    }

    /// Keeps the local search index in step with a promoted Wiki Page.
    fn index_search_documents(&self, validation: &ValidatedPromotion) -> Result<(), ConfigError> {
        let documents = page_search_documents(&validation.wiki_document);
        self.store.upsert_search_documents(&documents)?;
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
            result: ApplicationResult::Applied,
            status: ProposalStatus::Applied,
            commit,
            assertion_id: target.assertion_id.clone(),
            object_id: Some(target.object_id.clone()),
            candidate_id: document.frontmatter.candidate_id.clone(),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was already applied; the existing commit was reused".to_string(),
        })
    }

    fn replay_index(&self, document: &ProposalDocument, commit: &str) -> Result<(), ProposalError> {
        let target = &document.frontmatter.target;
        let wiki_path = wiki_page_path(&self.repository, &target.object_id);
        let wiki_content = read_optional(&wiki_path)?.ok_or_else(|| {
            ProposalError::Config(other_error("the applied Wiki Page is missing"))
        })?;
        let wiki_document = parse_wiki_page(&wiki_content)?;
        let assertion = wiki_document
            .find_assertion(target.assertion_id.as_deref().unwrap_or_default())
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
            page_id: target.object_id.clone(),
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
        self.store.save_object(&wiki_page_record(
            &wiki_document,
            &wiki_content,
            &self.repository,
        ))?;
        self.store.save_object(&assertion_record(
            &assertion,
            &wiki_document,
            &self.repository,
        ))?;
        self.store.save_candidate(&candidate_record(
            &candidate,
            &source.source.source_id,
            "accepted",
            document.frontmatter.candidate_id.as_deref(),
        ))?;
        self.store.save_source(&source.source)?;
        let mut record = proposal_record_from_document(document);
        record.status = ProposalStatus::Applied.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some(ApplicationResult::Applied.as_str().to_string());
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
        let issues = match error {
            ProposalError::Invalid { issues, .. } => issues.clone(),
            _ => Vec::new(),
        };
        let details = issues
            .iter()
            .map(|issue| issue.message().to_string())
            .collect::<Vec<_>>();
        let obsolete = issues
            .iter()
            .any(|issue| matches!(issue, ValidationIssue::Ambiguous(_)));
        let status = if obsolete {
            ProposalStatus::Obsolete
        } else {
            ProposalStatus::Failed
        };
        let now = Utc::now().to_rfc3339();
        let mut failed = document.clone();
        failed.frontmatter.status = status;
        failed.frontmatter.updated_at = now.clone();
        failed.frontmatter.validation_result = Some(status.as_str().to_string());
        failed.frontmatter.check_results = details.clone();
        failed.validation = render_validation(status.as_str(), &details, &now);
        failed.application = render_application(
            status.as_str(),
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
        let mut record = proposal_record_from_document(&failed);
        record.status = status.as_str().to_string();
        record.validation_result = Some(status.as_str().to_string());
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
            result: ApplicationResult::Failed,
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
        let mut record = proposal_record_from_document(&failed);
        record.status = ProposalStatus::Failed.as_str().to_string();
        record.validation_result = Some("passed".to_string());
        record.application_result = Some(ApplicationResult::Failed.as_str().to_string());
        record.application_actor = Some(actor.to_string());
        record.application_at = Some(now);
        record.application_error = Some(error.to_string());
        let _ = self.store.save_proposal(&record);
        ProposalError::Invalid {
            proposal_id: document.frontmatter.proposal_id.clone(),
            reason: "the promotion could not be applied".to_string(),
            issues: vec![ValidationIssue::Invalid(error.to_string())],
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

    fn revalidate(&self, document: &ProposalDocument) -> Result<ValidatedPromotion, ProposalError> {
        let target = &document.frontmatter.target;
        let candidate_id = document
            .frontmatter
            .candidate_id
            .clone()
            .unwrap_or_default();
        let source = self
            .find_source_with_candidate(&candidate_id)?
            .ok_or_else(|| {
                self.invalid(
                    document,
                    vec![ValidationIssue::Invalid(format!(
                        "the candidate {candidate_id} does not resolve to a Source"
                    ))],
                )
            })?;
        let candidate = source
            .source
            .candidate_assertions
            .iter()
            .find(|candidate| candidate.candidate_id == candidate_id)
            .cloned()
            .ok_or_else(|| {
                self.invalid(
                    document,
                    vec![ValidationIssue::Invalid(format!(
                        "the candidate {candidate_id} does not resolve to a Source"
                    ))],
                )
            })?;

        let mut errors: Vec<ValidationIssue> = Vec::new();
        if candidate.lifecycle_status == "suspected_duplicate" {
            errors.push(ValidationIssue::Invalid(
                "the candidate is marked suspected_duplicate and must be resolved first"
                    .to_string(),
            ));
        }
        if candidate.lifecycle_status == "rejected" {
            errors.push(ValidationIssue::Invalid(
                "the candidate was rejected".to_string(),
            ));
        }
        if !PROMOTABLE_CANDIDATE_STATUSES.contains(&candidate.lifecycle_status.as_str()) {
            errors.push(ValidationIssue::Invalid(format!(
                "the candidate lifecycle {} is not promotable",
                candidate.lifecycle_status
            )));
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
            errors.push(ValidationIssue::Invalid(
                "the evidence chunk set changed since the proposal was drafted".to_string(),
            ));
        }
        if let Err(error) = self.store.validate_citations(&candidate.citations) {
            errors.push(ValidationIssue::Invalid(error.to_string()));
        }
        for citation in &candidate.citations {
            if citation.chunk_set_id != source.source.chunk_set_id {
                errors.push(ValidationIssue::Invalid(format!(
                    "the citation for {} belongs to chunk set {}, not {}",
                    citation.chunk_id, citation.chunk_set_id, source.source.chunk_set_id
                )));
            }
        }

        let assertion_id = target.assertion_id.clone().unwrap_or_default();
        let wiki_path = wiki_page_path(&self.repository, &target.object_id);
        let current_wiki = read_optional(&wiki_path)?;
        if target.new_object {
            if current_wiki.is_some() {
                errors.push(ValidationIssue::Ambiguous(format!(
                    "the target page {} was created after the proposal was drafted",
                    target.object_id
                )));
            }
        } else {
            match (&current_wiki, &target.before_sha256) {
                (Some(content), Some(expected)) => {
                    let actual = sha256_hex(content.as_bytes());
                    if &actual != expected {
                        errors.push(ValidationIssue::Ambiguous(
                            "the target page changed after the proposal was drafted, so the patch is ambiguous"
                                .to_string(),
                        ));
                    }
                }
                (None, _) => errors.push(ValidationIssue::Ambiguous(format!(
                    "the target page {} no longer exists",
                    target.object_id
                ))),
                (Some(_), None) => errors.push(ValidationIssue::Ambiguous(
                    "the target page appeared after the proposal was drafted, so the patch is ambiguous"
                        .to_string(),
                )),
            }
        }

        if self.store.get_assertion(&assertion_id)?.is_some() {
            errors.push(ValidationIssue::Invalid(format!(
                "the stable id {} is already in use",
                assertion_id
            )));
        }

        let now = Utc::now().to_rfc3339();
        let wiki_document = match &current_wiki {
            Some(content) => match parse_wiki_page(content) {
                Ok(document) => document,
                Err(error) => {
                    errors.push(ValidationIssue::Invalid(error.to_string()));
                    WikiPageDocument::new(
                        target.object_id.clone(),
                        target.object_title.clone(),
                        "",
                        self.config.sensitivity.default,
                        now.clone(),
                    )
                }
            },
            None => WikiPageDocument::new(
                target.object_id.clone(),
                target.object_title.clone(),
                "",
                self.config.sensitivity.default,
                now.clone(),
            ),
        };
        if wiki_document.contains_text(&candidate.text) {
            errors.push(ValidationIssue::Invalid(
                "the candidate text is already a canonical assertion on the target page"
                    .to_string(),
            ));
        }
        if wiki_document.find_assertion(&assertion_id).is_some() {
            errors.push(ValidationIssue::Invalid(format!(
                "the stable id {} is already in use",
                assertion_id
            )));
        }
        for page in self.wiki_pages()? {
            if page.frontmatter.page_id == target.object_id {
                continue;
            }
            if page.contains_text(&candidate.text) {
                errors.push(ValidationIssue::Invalid(format!(
                    "the candidate text is already a canonical assertion on page {}",
                    page.frontmatter.page_id
                )));
            }
        }

        if !errors.is_empty() {
            return Err(self.invalid(document, errors));
        }

        let new_wiki_document = document_with_assertion(
            &wiki_document,
            &assertion_id,
            &candidate,
            &source.source.source_id,
            &source.source.title,
            &now,
        );
        let assertion = new_wiki_document
            .assertions
            .last()
            .cloned()
            .unwrap_or_else(|| AssertionBlock {
                assertion_id: assertion_id.clone(),
                label: assertion_label(&candidate.text),
                text: candidate.text.clone(),
                candidate_id: Some(candidate.candidate_id.clone()),
                source_id: Some(source.source.source_id.clone()),
                status: "active".to_string(),
                evidence_chunk_ids: Vec::new(),
            });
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
            candidate.promoted_assertion_id = Some(assertion_id.clone());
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

    fn invalid(&self, document: &ProposalDocument, issues: Vec<ValidationIssue>) -> ProposalError {
        ProposalError::Invalid {
            proposal_id: document.frontmatter.proposal_id.clone(),
            reason: "the proposal failed revalidation".to_string(),
            issues,
        }
    }

    /// Lists every Wiki Page that the daemon can read.
    fn wiki_pages(&self) -> Result<Vec<WikiPageDocument>, ConfigError> {
        list_wiki_documents(&self.repository)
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
                issues: Vec::new(),
            })?;
            let document = parse_wiki_page(&content)?;
            return Ok(ProposalTarget {
                object_id: document.frontmatter.page_id.clone(),
                object_title: document.frontmatter.title.clone(),
                object_type: "wiki_page".to_string(),
                file_path: Some(
                    relative_path(
                        &self.repository,
                        &wiki_page_path(&self.repository, &document.frontmatter.page_id),
                    )
                    .to_string(),
                ),
                new_object: false,
                before_sha256: Some(sha256_hex(content.as_bytes())),
                source_id: Some(source.source.source_id.clone()),
                candidate_status_before: None,
                assertion_id: None,
            });
        }
        let title = request
            .new_page_title
            .clone()
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| source.source.title.clone());
        let page_id = StableId::generate(PAGE_ID_PREFIX)?.as_str().to_string();
        Ok(ProposalTarget {
            object_id: page_id,
            object_title: title,
            object_type: "wiki_page".to_string(),
            file_path: None,
            new_object: true,
            before_sha256: None,
            source_id: Some(source.source.source_id.clone()),
            candidate_status_before: None,
            assertion_id: None,
        })
    }

    fn wiki_document(
        &self,
        target: &ProposalTarget,
        timestamp: &str,
    ) -> Result<WikiPageDocument, ProposalError> {
        let path = wiki_page_path(&self.repository, &target.object_id);
        match read_optional(&path)? {
            Some(content) => Ok(parse_wiki_page(&content)?),
            None => Ok(WikiPageDocument::new(
                target.object_id.clone(),
                target.object_title.clone(),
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
            validation_result: document.frontmatter.validation_result.clone().or_else(|| {
                record
                    .as_ref()
                    .and_then(|record| record.validation_result.clone())
            }),
            validation_errors: record
                .as_ref()
                .map(|record| record.validation_errors.clone())
                .unwrap_or_default(),
            validation: document.validation.clone(),
            author: document.frontmatter.author.clone(),
            risk: document.frontmatter.risk.clone(),
            approver: document.frontmatter.approver.clone(),
            applied_commit_subject: document.frontmatter.applied_commit_subject.clone(),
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
            result: ApplicationResult::Rejected,
            status: ProposalStatus::Rejected,
            commit: None,
            assertion_id: document.frontmatter.target.assertion_id.clone(),
            object_id: Some(document.frontmatter.target.object_id.clone()),
            candidate_id: document.frontmatter.candidate_id.clone(),
            validation_hash: document.frontmatter.validation_hash.clone(),
            errors: Vec::new(),
            message: "the proposal was rejected and its candidate lineage is preserved".to_string(),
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

struct ValidatedRelationshipPromotion {
    source: SourceManifest,
    candidate: CandidateRelationship,
    from_object_id: String,
    from_kind: String,
    to_object_id: String,
    to_kind: String,
    relationship: RelationshipRecord,
    new_source: SourceManifest,
    new_source_content: String,
}

struct ValidatedAreaPromotion {
    source: SourceManifest,
    hint: CandidateAreaHint,
    new_area_content: String,
    new_source_content: String,
}

/// Builds the index projection of a proposal record.
pub fn proposal_record_from_document(document: &ProposalDocument) -> ProposalRecord {
    let frontmatter = &document.frontmatter;
    let application = frontmatter.application.as_ref();
    ProposalRecord {
        proposal_id: frontmatter.proposal_id.clone(),
        kind: frontmatter.kind.as_str().to_string(),
        status: frontmatter.status.as_str().to_string(),
        title: frontmatter.title.clone(),
        candidate_id: frontmatter.candidate_id.clone(),
        source_id: frontmatter.source_id.clone(),
        target_page_id: Some(frontmatter.target.object_id.clone()),
        assertion_id: frontmatter.target.assertion_id.clone(),
        affected_ids: frontmatter.affected_ids.clone(),
        evidence_chunk_ids: frontmatter.evidence_chunk_ids.clone(),
        validation_hash: frontmatter.validation_hash.clone(),
        validation_result: None,
        validation_errors: Vec::new(),
        application_result: application.map(|application| application.result.as_str().to_string()),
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

fn wiki_page_record(document: &WikiPageDocument, content: &str, repository: &Path) -> ObjectRecord {
    ObjectRecord {
        object_id: document.frontmatter.page_id.clone(),
        object_type: "wiki_page".to_string(),
        file_path: relative_path(
            repository,
            &wiki_page_path(repository, &document.frontmatter.page_id),
        ),
        title: document.frontmatter.title.clone(),
        status: document.frontmatter.status.clone(),
        sensitivity: Some(document.frontmatter.sensitivity),
        updated_at: document.frontmatter.updated_at.clone(),
        content_hash: sha256_hex(content.as_bytes()),
    }
}

fn assertion_record(
    assertion: &AssertionBlock,
    document: &WikiPageDocument,
    repository: &Path,
) -> ObjectRecord {
    ObjectRecord {
        object_id: assertion.assertion_id.clone(),
        object_type: "assertion".to_string(),
        file_path: relative_path(
            repository,
            &wiki_page_path(repository, &document.frontmatter.page_id),
        ),
        title: assertion.label.clone(),
        status: assertion.status.clone(),
        sensitivity: Some(document.frontmatter.sensitivity),
        updated_at: document.frontmatter.updated_at.clone(),
        content_hash: sha256_hex(assertion.text.as_bytes()),
    }
}

fn relative_path(repository: &Path, path: &Path) -> String {
    path.strip_prefix(repository)
        .map(|stripped| stripped.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

fn document_with_assertion(
    document: &WikiPageDocument,
    assertion_id: &str,
    candidate: &CandidateAssertion,
    source_id: &str,
    source_title: &str,
    timestamp: &str,
) -> WikiPageDocument {
    let mut updated = document.clone();
    updated.frontmatter.updated_at = timestamp.to_string();
    updated.assertions.push(AssertionBlock {
        assertion_id: assertion_id.to_string(),
        label: assertion_label(&candidate.text),
        text: candidate.text.clone(),
        candidate_id: Some(candidate.candidate_id.clone()),
        source_id: Some(source_id.to_string()),
        status: "active".to_string(),
        evidence_chunk_ids: candidate
            .citations
            .iter()
            .map(|citation| citation.chunk_id.clone())
            .collect(),
    });
    add_source_link(&mut updated, source_id, source_title);
    updated
}

fn add_source_link(document: &mut WikiPageDocument, source_id: &str, source_title: &str) {
    if document
        .sources
        .iter()
        .any(|source| source.source_id == source_id)
    {
        return;
    }
    document.sources.push(WikiPageSource {
        source_id: source_id.to_string(),
        title: source_title.to_string(),
    });
}

fn normalize_canonical_text(text: &str) -> String {
    text.split_whitespace()
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn selected_is(assertion_id: &str, selected: &Option<String>) -> bool {
    selected.as_deref() == Some(assertion_id)
}

fn resolution_status(
    assertion_id: &str,
    outcome: Option<DisputeResolutionOutcome>,
    selected_assertion_id: &Option<String>,
    current_assertion: &AssertionBlock,
) -> String {
    match outcome {
        None => current_assertion.status.clone(),
        Some(DisputeResolutionOutcome::For) => {
            if selected_is(assertion_id, selected_assertion_id) {
                "active".to_string()
            } else {
                "deprecated".to_string()
            }
        }
        Some(DisputeResolutionOutcome::Against) => {
            if selected_is(assertion_id, selected_assertion_id) {
                "deprecated".to_string()
            } else {
                "active".to_string()
            }
        }
        Some(DisputeResolutionOutcome::Synthesis | DisputeResolutionOutcome::Obsolete) => {
            "deprecated".to_string()
        }
        Some(DisputeResolutionOutcome::Temporal) => "active".to_string(),
    }
}

fn set_assertion_status(
    page: &mut WikiPageDocument,
    assertion_id: &str,
    status: &str,
    timestamp: &str,
) {
    if let Some(assertion) = page.find_assertion_mut(assertion_id) {
        assertion.status = status.to_string();
    }
    page.frontmatter.updated_at = timestamp.to_string();
}

fn parse_dispute_status(value: &str) -> Option<DisputeTargetStatus> {
    match value {
        "resolving" => Some(DisputeTargetStatus::Resolving),
        "resolved" => Some(DisputeTargetStatus::Resolved),
        "obsolete" => Some(DisputeTargetStatus::Obsolete),
        _ => None,
    }
}

fn parse_dispute_outcome(value: &str) -> Option<DisputeResolutionOutcome> {
    match value {
        "resolved_for" => Some(DisputeResolutionOutcome::For),
        "resolved_against" => Some(DisputeResolutionOutcome::Against),
        "resolved_synthesis" => Some(DisputeResolutionOutcome::Synthesis),
        "resolved_temporal" => Some(DisputeResolutionOutcome::Temporal),
        "resolved_obsolete" => Some(DisputeResolutionOutcome::Obsolete),
        _ => None,
    }
}

fn render_citation_evidence(citations: &[CitationReference]) -> String {
    let mut evidence = String::new();
    for citation in citations {
        evidence.push_str(&format!(
            "- `{}` in chunk set `{}` (sha256 `{}`)\n",
            citation.chunk_id, citation.chunk_set_id, citation.content_sha256
        ));
    }
    evidence.trim_end().to_string()
}

fn render_dispute_before(target: &ProposalTarget, dispute_content: Option<&str>) -> String {
    let mut before = format!("### {}\n\n", target.object_id);
    match dispute_content {
        Some(content) => before.push_str(content.trim_end()),
        None => before.push_str("(absent)"),
    }
    before.push_str("\n\n");
    before.trim_end().to_string()
}

fn render_dispute_after(target: &ProposalTarget, dispute_content: &str) -> String {
    let mut after = format!("### {}\n\n", target.object_id);
    after.push_str(dispute_content.trim_end());
    after.push_str("\n\n");
    after.trim_end().to_string()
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

fn render_before(target: &ProposalTarget, wiki_content: Option<&str>) -> String {
    let mut before = format!("### {}\n\n", target.object_id);
    match wiki_content {
        Some(content) => before.push_str(content.trim_end()),
        None => before.push_str("(absent)"),
    }
    before.push_str("\n\n");
    if let Some(source_id) = &target.source_id {
        before.push_str(&format!("### source {source_id}\n\n"));
        before.push_str(&format!(
            "- candidate status: {}\n",
            target
                .candidate_status_before
                .as_deref()
                .unwrap_or("unknown")
        ));
    }
    before.trim_end().to_string()
}

fn render_after(target: &ProposalTarget, wiki_content: &str) -> String {
    let mut after = format!("### {}\n\n", target.object_id);
    after.push_str(wiki_content.trim_end());
    after.push_str("\n\n");
    if let Some(source_id) = &target.source_id {
        after.push_str(&format!("### source {source_id}\n\n"));
        after.push_str(&format!(
            "- candidate status: accepted\n- assertion: `{}`\n",
            target.assertion_id.clone().unwrap_or_default()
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

fn render_relationship_evidence(validation: &ValidatedRelationshipPromotion) -> String {
    let mut evidence = String::new();
    evidence.push_str(&format!(
        "- candidate relationship: `{}`\n",
        validation.candidate.candidate_relationship_id
    ));
    evidence.push_str(&format!(
        "- from: `{}` ({})\n",
        validation.from_object_id, validation.from_kind
    ));
    evidence.push_str(&format!(
        "- to: `{}` ({})\n",
        validation.to_object_id, validation.to_kind
    ));
    evidence.push_str(&format!(
        "- relation type: {}\n",
        validation.candidate.relation_type
    ));
    evidence.push_str(&format!(
        "- confidence: {:.2}\n",
        validation.candidate.confidence
    ));
    evidence.push_str(&format!(
        "- extraction: {}\n- source: {}\n",
        validation.candidate.extraction_record_id, validation.source.source.source_id
    ));
    for citation in &validation.candidate.citations {
        evidence.push_str(&format!(
            "- `{}` in chunk set `{}` (sha256 `{}`)\n",
            citation.chunk_id, citation.chunk_set_id, citation.content_sha256
        ));
    }
    evidence.trim_end().to_string()
}

fn render_area_hint_evidence(hint: &CandidateAreaHint) -> String {
    let mut evidence = format!(
        "- candidate area: {}\n- title: {}\n- aliases: {}\n- confidence: {:.2}\n- extraction: {}\n",
        hint.candidate_area_id,
        hint.title,
        hint.aliases.join("; "),
        hint.confidence,
        hint.extraction_record_id
    );
    if !hint.inclusion_criteria.is_empty() {
        evidence.push_str(&format!(
            "- inclusion criteria: {}\n",
            hint.inclusion_criteria
        ));
    }
    for citation in &hint.citations {
        evidence.push_str(&format!(
            "- `{}` in chunk set `{}` (sha256 `{}`)\n",
            citation.chunk_id, citation.chunk_set_id, citation.content_sha256
        ));
    }
    evidence.trim_end().to_string()
}

fn render_relationship_before(validation: &ValidatedRelationshipPromotion) -> String {
    let candidate = &validation.candidate;
    let mut before = format!(
        "### candidate {}\n\n- from: `{}` ({})\n- to: `{}` ({})\n- relation type: {}\n- confidence: {:.2}\n- lifecycle: {}\n",
        candidate.candidate_relationship_id,
        candidate.from_page_id.clone().unwrap_or_default(),
        candidate.from_page_title,
        candidate.to_page_id.clone().unwrap_or_default(),
        candidate.to_page_title,
        candidate.relation_type,
        candidate.confidence,
        candidate.lifecycle_status
    );
    before.push_str("\n### source\n\n");
    before.push_str(&render_source_page(&validation.source.source));
    before.trim_end().to_string()
}

fn render_relationship_after(
    validation: &ValidatedRelationshipPromotion,
) -> Result<String, ConfigError> {
    let mut after = render_relationship_before(validation);
    after.push_str("\n\n### relationship record\n\n");
    after.push_str(render_relationship(&validation.relationship)?.trim_end());
    Ok(after.trim_end().to_string())
}

fn relationship_validation_hash(relationship: &RelationshipRecord) -> String {
    let mut hasher = Sha256::new();
    hasher.update(relationship.relationship_id.as_bytes());
    hasher.update([0]);
    hasher.update(relationship.from_id.as_bytes());
    hasher.update([0]);
    hasher.update(relationship.to_id.as_bytes());
    hasher.update([0]);
    hasher.update(relationship.relationship_type.as_bytes());
    for chunk_id in &relationship.evidence_chunk_ids {
        hasher.update([0]);
        hasher.update(chunk_id.as_bytes());
    }
    format!("{:x}", hasher.finalize())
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
    let mut application =
        format!("- result: {result}\n- actor: {actor}\n- applied_at: {timestamp}\n");
    application.push_str(&format!("- base commit: {}\n", base_commit.unwrap_or("-")));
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
    proposal.push_str(&format!(
        "## Before\n\n{}\n",
        fence_content(document.before.trim())
    ));
    proposal.push_str(&format!(
        "## After\n\n{}\n",
        fence_content(document.after.trim())
    ));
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
        before: extract_fenced(&section("## Before")).unwrap_or_else(|| section("## Before")),
        after: extract_fenced(&section("## After")).unwrap_or_else(|| section("## After")),
        validation: section("## Validation"),
        application: section("## Application"),
    })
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
    hasher.update(target.object_id.as_bytes());
    hasher.update([0]);
    hasher.update(target.assertion_id.clone().unwrap_or_default().as_bytes());
    for citation in citations {
        hasher.update([0]);
        hasher.update(citation.chunk_id.as_bytes());
        hasher.update([0]);
        hasher.update(citation.content_sha256.as_bytes());
    }
    if let Some(hash) = &target.before_sha256 {
        hasher.update([0]);
        hasher.update(hash.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

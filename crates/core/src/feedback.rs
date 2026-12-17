use std::{path::PathBuf, sync::Arc};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    config::Config,
    extraction::{IngestionModelClient, ModelCompletionRequest, render_source_page},
    ids::StableId,
    proposals::{CandidatePromotionRequest, ProposalService},
    repo::{ConfigError, other_error},
    runtime::{FeedbackExtraction, InteractionRaw, QueryCitation, RuntimeStore},
};

pub const FEEDBACK_PROMPT_TEMPLATE_ID: &str = "governed-feedback-v1";
pub const FEEDBACK_PROMPT_SCHEMA_VERSION: &str = "governed-feedback-schema-v1";
pub const FEEDBACK_PROMPT_TEMPLATE: &str = r#"You are the governed feedback extractor for LLMCorpus.
Return only one JSON object. Never generate Stable IDs. Never claim that knowledge changed.
Use action only from: correction, contradiction, new_claim, new_page_candidate, merge_candidate, split_candidate, scope_issue.
For correction, new_claim, or new_page_candidate, return one candidate_assertion with text, classification, confidence from 0.0 to 1.0, and citation_id matching the supplied answer citations.
For other actions, omit candidate_assertion and explain the bounded scope_warning."#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackAction {
    Correction,
    Contradiction,
    NewClaim,
    NewPageCandidate,
    MergeCandidate,
    SplitCandidate,
    ScopeIssue,
}

impl FeedbackAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Correction => "correction",
            Self::Contradiction => "contradiction",
            Self::NewClaim => "new_claim",
            Self::NewPageCandidate => "new_page_candidate",
            Self::MergeCandidate => "merge_candidate",
            Self::SplitCandidate => "split_candidate",
            Self::ScopeIssue => "scope_issue",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "correction" => Some(Self::Correction),
            "contradiction" => Some(Self::Contradiction),
            "new_claim" => Some(Self::NewClaim),
            "new_page_candidate" => Some(Self::NewPageCandidate),
            "merge_candidate" => Some(Self::MergeCandidate),
            "split_candidate" => Some(Self::SplitCandidate),
            "scope_issue" => Some(Self::ScopeIssue),
            _ => None,
        }
    }

    fn requires_candidate(&self) -> bool {
        matches!(
            self,
            Self::Correction | Self::NewClaim | Self::NewPageCandidate
        )
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ConfirmFeedbackRequest {
    pub feedback_action: String,
    pub feedback_text: String,
    pub actor: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct FeedbackConfirmation {
    pub interaction: InteractionRaw,
    pub extraction: FeedbackExtraction,
    pub proposal: Option<crate::proposals::ProposalView>,
}

#[derive(Clone)]
pub struct FeedbackService {
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
    proposals: Arc<ProposalService>,
    model: Arc<dyn IngestionModelClient>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedbackModelOutput {
    action: String,
    #[serde(default)]
    candidate_assertion: Option<FeedbackModelAssertion>,
    #[serde(default)]
    scope_warning: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedbackModelAssertion {
    text: String,
    classification: String,
    confidence: f64,
    citation_id: usize,
}

impl FeedbackService {
    pub fn new(
        repository: impl Into<PathBuf>,
        config: Config,
        store: RuntimeStore,
        proposals: Arc<ProposalService>,
        model: Arc<dyn IngestionModelClient>,
    ) -> Self {
        Self {
            repository: repository.into(),
            config,
            store,
            proposals,
            model,
        }
    }

    pub async fn confirm(
        &self,
        run_id: &str,
        request: ConfirmFeedbackRequest,
    ) -> Result<FeedbackConfirmation, ConfigError> {
        let action = FeedbackAction::parse(request.feedback_action.trim()).ok_or_else(|| {
            ConfigError::Invalid("feedback_action is outside the controlled vocabulary".into())
        })?;
        let feedback_text = request.feedback_text.trim().to_string();
        if feedback_text.is_empty() {
            return Err(ConfigError::Invalid("feedback_text cannot be empty".into()));
        }
        let run = self
            .store
            .get_query_run(run_id)?
            .ok_or_else(|| ConfigError::Invalid("query run does not exist".into()))?;
        if run.state != "answered" {
            return Err(ConfigError::Invalid(
                "feedback can be confirmed only on an answered query run".into(),
            ));
        }

        let now = Utc::now().to_rfc3339();
        let content = json!({
            "run_id": run.run_id,
            "session_id": run.session_id,
            "question": run.query,
            "answer_markdown": run.answer_markdown,
            "feedback_action": action.as_str(),
            "feedback_text": feedback_text,
            "citations": run.citations,
            "evidence_bundle_sha256": run.evidence_bundle_sha256,
        });
        let content_json = serde_json::to_string(&content).map_err(other_error)?;
        let interaction = InteractionRaw {
            interaction_id: StableId::generate("ixraw_")?.as_str().to_string(),
            run_id: run.run_id.clone(),
            session_id: run.session_id.clone(),
            question: run.query.clone(),
            answer_markdown: run.answer_markdown.clone(),
            feedback_action: action.as_str().to_string(),
            feedback_text,
            citations: run.citations.clone(),
            evidence_bundle_sha256: run.evidence_bundle_sha256.clone(),
            content_sha256: hash_text(&content_json),
            created_at: now.clone(),
        };
        self.store.save_interaction_raw(&interaction)?;

        let extraction_id = StableId::generate("fext_")?.as_str().to_string();
        let prompt_path = self
            .config
            .runtime
            .home
            .join("feedback")
            .join("prompts")
            .join(format!("{extraction_id}.txt"));
        let response_path = self
            .config
            .runtime
            .home
            .join("feedback")
            .join("responses")
            .join(format!("{extraction_id}.txt"));
        let prompt = format!(
            "{FEEDBACK_PROMPT_TEMPLATE}\n\n{}",
            serde_json::to_string_pretty(&content).map_err(other_error)?
        );
        if let Some(parent) = prompt_path.parent() {
            std::fs::create_dir_all(parent).map_err(other_error)?;
        }
        if let Some(parent) = response_path.parent() {
            std::fs::create_dir_all(parent).map_err(other_error)?;
        }
        std::fs::write(&prompt_path, &prompt).map_err(other_error)?;

        let mut extraction = FeedbackExtraction {
            feedback_extraction_id: extraction_id.clone(),
            interaction_id: interaction.interaction_id.clone(),
            run_id: run.run_id.clone(),
            feedback_action: action.as_str().to_string(),
            model: self.config.model.ingestion_model.clone(),
            prompt_template_id: FEEDBACK_PROMPT_TEMPLATE_ID.to_string(),
            prompt_template_sha256: hash_text(FEEDBACK_PROMPT_TEMPLATE),
            prompt_schema_version: FEEDBACK_PROMPT_SCHEMA_VERSION.to_string(),
            input_sha256: hash_text(&prompt),
            output_sha256: None,
            usage: None,
            attempt_count: 1,
            state: "running".to_string(),
            error: None,
            candidate_id: None,
            proposal_id: None,
            scope_warning: None,
            prompt_path: prompt_path.to_string_lossy().into_owned(),
            response_path: response_path.to_string_lossy().into_owned(),
            normalized_output_json: None,
            started_at: now,
            completed_at: None,
        };
        self.store.save_feedback_extraction(&extraction)?;

        let completion = self.complete_model(&extraction, &prompt).await;
        let response_text = match completion {
            Ok(response) => {
                std::fs::write(&response_path, &response.response_text).map_err(other_error)?;
                extraction.usage = Some(response.usage);
                response.response_text
            }
            Err(error) => {
                std::fs::write(&response_path, error.to_string()).map_err(other_error)?;
                extraction.state = "dead_letter".to_string();
                extraction.error = Some(error.to_string());
                extraction.completed_at = Some(Utc::now().to_rfc3339());
                self.store.save_feedback_extraction(&extraction)?;
                return Err(ConfigError::Other(error));
            }
        };

        let parsed = self.validate_model_output(&response_text, action, &run.citations);
        let output = match parsed {
            Ok(output) => output,
            Err(error) => {
                extraction.state = "failed".to_string();
                extraction.error = Some(error.to_string());
                extraction.output_sha256 = Some(hash_text(&response_text));
                extraction.completed_at = Some(Utc::now().to_rfc3339());
                self.store.save_feedback_extraction(&extraction)?;
                return Err(ConfigError::Other(error));
            }
        };

        let normalized = serde_json::to_value(&output).map_err(other_error)?;
        extraction.output_sha256 = Some(hash_text(&response_text));
        extraction.normalized_output_json =
            Some(serde_json::to_string(&normalized).map_err(other_error)?);
        extraction.scope_warning = output
            .scope_warning
            .clone()
            .filter(|warning| !warning.trim().is_empty());

        let proposal = if let Some(model_candidate) = output.candidate_assertion {
            let candidate_id = self.capture_candidate(
                &interaction,
                &extraction.feedback_extraction_id,
                &model_candidate,
            )?;
            extraction.candidate_id = Some(candidate_id.clone());
            let citation = model_candidate.citation(run.citations.as_slice())?;
            let target_page_id = self
                .store
                .get_assertion(&citation.assertion_id)?
                .map(|assertion| assertion.page_id);
            let proposal = self
                .proposals
                .create_candidate_promotion(CandidatePromotionRequest {
                    candidate_id,
                    target_page_id,
                    new_page_title: None,
                    reason: Some(interaction.feedback_text.clone()),
                    actor: request.actor.unwrap_or_else(|| "local-user".to_string()),
                })
                .map_err(|error| ConfigError::Other(anyhow::anyhow!(error.to_string())))?;
            extraction.proposal_id = Some(proposal.proposal_id.clone());
            Some(proposal)
        } else {
            None
        };

        extraction.state = "completed".to_string();
        extraction.completed_at = Some(Utc::now().to_rfc3339());
        self.store.save_feedback_extraction(&extraction)?;
        Ok(FeedbackConfirmation {
            interaction,
            extraction,
            proposal,
        })
    }

    async fn complete_model(
        &self,
        extraction: &FeedbackExtraction,
        prompt: &str,
    ) -> anyhow::Result<crate::extraction::ModelCompletionResponse> {
        let client = self.model.clone();
        let request = ModelCompletionRequest {
            model: self.config.model.ingestion_model.clone(),
            system_prompt: FEEDBACK_PROMPT_TEMPLATE.to_string(),
            user_prompt: prompt.to_string(),
            max_output_tokens: self.config.query_agent.max_output_tokens,
            api_key: self
                .config
                .model
                .api_key_env
                .as_ref()
                .and_then(|name| std::env::var(name).ok().filter(|value| !value.is_empty())),
        };
        let response = tokio::task::spawn_blocking(move || client.complete(&request)).await??;
        if response.content.trim() != response.response_text.trim() {
            return Err(anyhow::anyhow!(
                "model response metadata does not match its content"
            ));
        }
        if response.usage.total_tokens == 0 {
            return Err(anyhow::anyhow!("model response does not contain usage"));
        }
        let _ = extraction;
        Ok(response)
    }

    fn validate_model_output(
        &self,
        response_text: &str,
        requested_action: FeedbackAction,
        citations: &[QueryCitation],
    ) -> anyhow::Result<FeedbackModelOutput> {
        let output: FeedbackModelOutput = serde_json::from_str(response_text.trim())?;
        let action = FeedbackAction::parse(output.action.trim())
            .ok_or_else(|| anyhow::anyhow!("model returned an unknown feedback action"))?;
        if action != requested_action {
            anyhow::bail!("model action does not match the confirmed feedback action");
        }
        if action.requires_candidate() {
            let candidate = output.candidate_assertion.as_ref().ok_or_else(|| {
                anyhow::anyhow!("the feedback action requires one candidate assertion")
            })?;
            candidate.validate(citations)?;
        } else if output.candidate_assertion.is_some() {
            anyhow::bail!("this feedback action cannot produce a candidate assertion");
        }
        Ok(output)
    }

    fn capture_candidate(
        &self,
        interaction: &InteractionRaw,
        feedback_extraction_id: &str,
        model_candidate: &FeedbackModelAssertion,
    ) -> Result<String, ConfigError> {
        let citation = model_candidate.citation(interaction.citations.as_slice())?;
        let mut source = self
            .store
            .get_source(&citation.source_id)?
            .ok_or_else(|| ConfigError::Invalid("the cited Source does not exist".into()))?;
        let candidate_id = StableId::generate("cad_")?.as_str().to_string();
        source
            .candidate_assertions
            .push(crate::extraction::CandidateAssertion {
                candidate_id: candidate_id.clone(),
                text: model_candidate.text.trim().to_string(),
                confidence: model_candidate.confidence,
                classification: model_candidate.classification.trim().to_string(),
                citations: vec![crate::chunks::CitationReference {
                    chunk_set_id: citation.chunk_set_id.clone(),
                    chunk_id: citation.chunk_id.clone(),
                    content_sha256: citation.chunk_sha256.clone(),
                }],
                extraction_record_id: feedback_extraction_id.to_string(),
                lifecycle_status: "new".to_string(),
                promoted_assertion_id: None,
            });
        source.updated_at = Utc::now().to_rfc3339();
        let source_path = self
            .repository
            .join("sources")
            .join(format!("{}.md", source.source_id));
        std::fs::write(&source_path, render_source_page(&source)).map_err(other_error)?;
        crate::ingestion::commit_authoritative_file(
            &self.repository,
            &source_path,
            &self.config,
            &format!("feat(feedback): capture candidate {candidate_id}"),
        )?;
        self.store.save_source(&source)?;
        Ok(candidate_id)
    }
}

impl FeedbackModelAssertion {
    fn validate(&self, citations: &[QueryCitation]) -> anyhow::Result<()> {
        if self.text.trim().is_empty()
            || self.classification.trim().is_empty()
            || !(0.0..=1.0).contains(&self.confidence)
        {
            anyhow::bail!("model candidate assertion contains invalid required values");
        }
        self.citation(citations)?;
        Ok(())
    }

    fn citation(&self, citations: &[QueryCitation]) -> anyhow::Result<QueryCitation> {
        citations
            .iter()
            .find(|citation| citation.citation_id == self.citation_id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("model cited a citation outside the Evidence Bundle"))
    }
}

fn hash_text(value: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(value.as_bytes());
    format!("sha256:{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::FeedbackAction;

    #[test]
    fn recognizes_the_complete_controlled_action_vocabulary() {
        let actions = [
            (FeedbackAction::Correction, "correction"),
            (FeedbackAction::Contradiction, "contradiction"),
            (FeedbackAction::NewClaim, "new_claim"),
            (FeedbackAction::NewPageCandidate, "new_page_candidate"),
            (FeedbackAction::MergeCandidate, "merge_candidate"),
            (FeedbackAction::SplitCandidate, "split_candidate"),
            (FeedbackAction::ScopeIssue, "scope_issue"),
        ];
        for (action, name) in actions {
            assert_eq!(action.as_str(), name);
            assert_eq!(FeedbackAction::parse(name), Some(action));
        }
        assert_eq!(FeedbackAction::parse("chat_message"), None);
    }

    #[test]
    fn only_claim_shaping_actions_require_a_candidate() {
        assert!(FeedbackAction::Correction.requires_candidate());
        assert!(FeedbackAction::NewClaim.requires_candidate());
        assert!(FeedbackAction::NewPageCandidate.requires_candidate());
        assert!(!FeedbackAction::Contradiction.requires_candidate());
        assert!(!FeedbackAction::MergeCandidate.requires_candidate());
        assert!(!FeedbackAction::SplitCandidate.requires_candidate());
        assert!(!FeedbackAction::ScopeIssue.requires_candidate());
    }
}

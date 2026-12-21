use rusqlite::OptionalExtension;

use crate::{
    proposals::{AssertionRecord, CandidateRecord, ObjectRecord, ProposalRecord},
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
};

impl RuntimeStore {
    /// Removes every derived knowledge projection so it can be rebuilt from the Markdown.
    pub fn clear_knowledge_projections(&self) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute_batch(
                "DELETE FROM assertions; DELETE FROM objects; DELETE FROM candidates; DELETE FROM disputes; DELETE FROM sources;",
            )
            .map_err(other_error)?;
        Ok(())
    }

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

    pub fn get_assertion(
        &self,
        assertion_id: &str,
    ) -> Result<Option<AssertionRecord>, ConfigError> {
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

    pub fn save_object(&self, record: &ObjectRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO objects (object_id, object_type, file_path, title, status, sensitivity, updated_at, content_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(object_id) DO UPDATE SET
                   object_type = excluded.object_type,
                   file_path = excluded.file_path,
                   title = excluded.title,
                   status = excluded.status,
                   sensitivity = excluded.sensitivity,
                   updated_at = excluded.updated_at,
                   content_hash = excluded.content_hash",
                rusqlite::params![
                    record.object_id,
                    record.object_type,
                    record.file_path,
                    record.title,
                    record.status,
                    record.sensitivity.map(|sensitivity| sensitivity.as_str().to_string()),
                    record.updated_at,
                    record.content_hash
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_object(&self, object_id: &str) -> Result<Option<ObjectRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT object_id, object_type, file_path, title, status, sensitivity, updated_at, content_hash FROM objects WHERE object_id = ?1",
                [object_id],
                map_object,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn list_objects(&self) -> Result<Vec<ObjectRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT object_id, object_type, file_path, title, status, sensitivity, updated_at, content_hash FROM objects ORDER BY object_type, object_id")
            .map_err(other_error)?;
        statement
            .query_map([], map_object)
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

    pub fn get_candidate(
        &self,
        candidate_id: &str,
    ) -> Result<Option<CandidateRecord>, ConfigError> {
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

fn map_object(row: &rusqlite::Row<'_>) -> rusqlite::Result<ObjectRecord> {
    Ok(ObjectRecord {
        object_id: row.get(0)?,
        object_type: row.get(1)?,
        file_path: row.get(2)?,
        title: row.get(3)?,
        status: row.get(4)?,
        sensitivity: row
            .get::<_, Option<String>>(5)?
            .map(|value| match value.as_str() {
                "public" => crate::config::Sensitivity::Public,
                "private" => crate::config::Sensitivity::Private,
                _ => crate::config::Sensitivity::LocalOnly,
            }),
        updated_at: row.get(6)?,
        content_hash: row.get(7)?,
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

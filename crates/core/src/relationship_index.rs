use rusqlite::OptionalExtension;

use crate::{
    relationships::RelationshipRecord,
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
};

impl RuntimeStore {
    /// Removes every derived Relationship Record projection.
    pub fn clear_relationship_projections(&self) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute_batch("DELETE FROM relationships;")
            .map_err(other_error)?;
        Ok(())
    }

    /// Stores one Relationship Record in the derived index.
    pub fn save_relationship(&self, record: &RelationshipRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO relationships (relationship_id, kind, from_id, to_id, relationship_type, status, confidence, evidence_assertion_ids_json, evidence_chunk_ids_json, created_from_candidate_relationship_id, source_id, extraction_id, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                 ON CONFLICT(relationship_id) DO UPDATE SET
                   kind = excluded.kind,
                   from_id = excluded.from_id,
                   to_id = excluded.to_id,
                   relationship_type = excluded.relationship_type,
                   status = excluded.status,
                   confidence = excluded.confidence,
                   evidence_assertion_ids_json = excluded.evidence_assertion_ids_json,
                   evidence_chunk_ids_json = excluded.evidence_chunk_ids_json,
                   created_from_candidate_relationship_id = excluded.created_from_candidate_relationship_id,
                   source_id = excluded.source_id,
                   extraction_id = excluded.extraction_id,
                   updated_at = excluded.updated_at",
                rusqlite::params![
                    record.relationship_id,
                    record.kind,
                    record.from_id,
                    record.to_id,
                    record.relationship_type,
                    record.status,
                    record.confidence,
                    serde_json::to_string(&record.evidence_assertion_ids).map_err(other_error)?,
                    serde_json::to_string(&record.evidence_chunk_ids).map_err(other_error)?,
                    record.created_from_candidate_relationship_id,
                    record.source_id,
                    record.extraction_id,
                    record.created_at,
                    record.updated_at,
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    /// Reads one Relationship Record from the derived index.
    pub fn get_relationship(
        &self,
        relationship_id: &str,
    ) -> Result<Option<RelationshipRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT relationship_id, kind, from_id, to_id, relationship_type, status, confidence, evidence_assertion_ids_json, evidence_chunk_ids_json, created_from_candidate_relationship_id, source_id, extraction_id, created_at, updated_at FROM relationships WHERE relationship_id = ?1",
                [relationship_id],
                map_relationship,
            )
            .optional()
            .map_err(other_error)
    }

    /// Lists every Relationship Record of the derived index.
    pub fn list_relationships(&self) -> Result<Vec<RelationshipRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare(
                "SELECT relationship_id, kind, from_id, to_id, relationship_type, status, confidence, evidence_assertion_ids_json, evidence_chunk_ids_json, created_from_candidate_relationship_id, source_id, extraction_id, created_at, updated_at FROM relationships ORDER BY created_at, relationship_id",
            )
            .map_err(other_error)?;
        statement
            .query_map([], map_relationship)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }
}

fn map_relationship(row: &rusqlite::Row<'_>) -> rusqlite::Result<RelationshipRecord> {
    let evidence_assertion_ids: String = row.get(7)?;
    let evidence_chunk_ids: String = row.get(8)?;
    Ok(RelationshipRecord {
        api_version: 1,
        relationship_id: row.get(0)?,
        kind: row.get(1)?,
        from_id: row.get(2)?,
        to_id: row.get(3)?,
        relationship_type: row.get(4)?,
        status: row.get(5)?,
        confidence: row.get(6)?,
        evidence_assertion_ids: serde_json::from_str(&evidence_assertion_ids).unwrap_or_default(),
        evidence_chunk_ids: serde_json::from_str(&evidence_chunk_ids).unwrap_or_default(),
        created_from_candidate_relationship_id: row.get(9)?,
        source_id: row.get(10)?,
        extraction_id: row.get(11)?,
        created_at: row.get(12)?,
        updated_at: row.get(13)?,
    })
}

fn lock_error() -> ConfigError {
    other_error("the runtime index is locked")
}

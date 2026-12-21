use rusqlite::OptionalExtension;
use serde::Serialize;

use crate::{
    disputes::DisputePageDocument,
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
};

#[derive(Debug, Clone, Serialize)]
pub struct DisputeRecord {
    pub dispute_id: String,
    pub document: DisputePageDocument,
}

impl RuntimeStore {
    pub fn clear_dispute_projections(&self) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute_batch("DELETE FROM disputes;")
            .map_err(other_error)?;
        Ok(())
    }

    pub fn save_dispute(&self, record: &DisputeRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let document = serde_json::to_string(&record.document).map_err(other_error)?;
        connection
            .execute(
                "INSERT INTO disputes (dispute_id, document_json) VALUES (?1, ?2)
                 ON CONFLICT(dispute_id) DO UPDATE SET document_json = excluded.document_json",
                rusqlite::params![record.dispute_id, document],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_dispute(&self, dispute_id: &str) -> Result<Option<DisputeRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let document_json: Option<String> = connection
            .query_row(
                "SELECT document_json FROM disputes WHERE dispute_id = ?1",
                [dispute_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(other_error)?;
        document_json
            .map(|document_json| {
                serde_json::from_str::<DisputePageDocument>(&document_json)
                    .map(|document| DisputeRecord {
                        dispute_id: document.frontmatter.dispute_id.clone(),
                        document,
                    })
                    .map_err(other_error)
            })
            .transpose()
    }

    pub fn list_dispute_records(&self) -> Result<Vec<DisputeRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT document_json FROM disputes ORDER BY dispute_id")
            .map_err(other_error)?;
        let records = statement
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)?;
        records
            .iter()
            .map(|document_json| {
                serde_json::from_str::<DisputePageDocument>(document_json)
                    .map(|document| DisputeRecord {
                        dispute_id: document.frontmatter.dispute_id.clone(),
                        document,
                    })
                    .map_err(other_error)
            })
            .collect()
    }
}

fn lock_error() -> ConfigError {
    ConfigError::Invalid("runtime index lock is unavailable".into())
}

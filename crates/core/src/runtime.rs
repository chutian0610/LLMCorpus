use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use fs2::FileExt;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::device::{ensure_device_identity, validate_device_identity};
use crate::repo::{ConfigError, other_error};

const DATABASE_FILE: &str = "index.sqlite3";
const LOCK_FILE: &str = "daemon.lock";
pub const RUNTIME_SCHEMA_VERSION: i32 = 11;

const AREA_CLASSIFICATION_COLUMNS_SQL: &str = r#"
                    ALTER TABLE sources ADD COLUMN primary_area_id TEXT;
                    ALTER TABLE sources ADD COLUMN topics_json TEXT NOT NULL DEFAULT '[]';
"#;

const SOURCE_AND_EXTRACTION_SCHEMA_SQL: &str = r#"
                    CREATE TABLE IF NOT EXISTS sources (
                        source_id TEXT PRIMARY KEY,
                        sensitivity TEXT NOT NULL DEFAULT 'local-only',
                        original_raw_id TEXT NOT NULL UNIQUE,
                        readable_raw_id TEXT NOT NULL,
                        chunk_set_id TEXT NOT NULL,
                        title TEXT NOT NULL,
                        lifecycle_status TEXT NOT NULL,
                        extraction_status TEXT NOT NULL,
                        extraction_record_id TEXT,
                        summary TEXT NOT NULL,
                        key_points_json TEXT NOT NULL,
                        structure TEXT NOT NULL,
                        candidate_assertions_json TEXT NOT NULL,
                        candidate_relationships_json TEXT NOT NULL,
                        candidate_classifications_json TEXT NOT NULL,
                        candidate_area_hints_json TEXT NOT NULL DEFAULT '[]',
                        candidate_topic_hints_json TEXT NOT NULL DEFAULT '[]',
                        primary_area_id TEXT,
                        topics_json TEXT NOT NULL DEFAULT '[]',
                        created_at TEXT NOT NULL,
                        updated_at TEXT NOT NULL
                    );
                    CREATE TABLE IF NOT EXISTS extraction_records (
                        extraction_id TEXT PRIMARY KEY,
                        source_id TEXT,
                        raw_id TEXT NOT NULL,
                        chunk_set_id TEXT NOT NULL,
                        model TEXT NOT NULL,
                        prompt_template_id TEXT NOT NULL,
                        prompt_template_sha256 TEXT NOT NULL,
                        prompt_schema_version TEXT NOT NULL,
                        input_chunks_json TEXT NOT NULL,
                        output_sha256 TEXT,
                        prompt_tokens INTEGER,
                        completion_tokens INTEGER,
                        total_tokens INTEGER,
                        started_at TEXT NOT NULL,
                        completed_at TEXT,
                        attempt_count INTEGER NOT NULL,
                        state TEXT NOT NULL,
                        error TEXT,
                        prompt_path TEXT NOT NULL,
                        response_path TEXT NOT NULL,
                        normalized_output_json TEXT
                    );
"#;

const PROMOTION_SCHEMA_SQL: &str = r#"
                    CREATE TABLE IF NOT EXISTS proposals (
                        proposal_id TEXT PRIMARY KEY,
                        kind TEXT NOT NULL,
                        status TEXT NOT NULL,
                        title TEXT NOT NULL,
                        candidate_id TEXT,
                        source_id TEXT,
                        target_page_id TEXT,
                        assertion_id TEXT,
                        affected_ids_json TEXT NOT NULL,
                        evidence_chunk_ids_json TEXT NOT NULL,
                        validation_hash TEXT,
                        validation_result TEXT,
                        validation_errors_json TEXT NOT NULL,
                        application_result TEXT,
                        application_commit TEXT,
                        application_actor TEXT,
                        application_at TEXT,
                        application_error TEXT,
                        created_at TEXT NOT NULL,
                        updated_at TEXT NOT NULL
                    );
                    CREATE TABLE IF NOT EXISTS assertions (
                        assertion_id TEXT PRIMARY KEY,
                        page_id TEXT NOT NULL,
                        candidate_id TEXT,
                        source_id TEXT,
                        label TEXT NOT NULL,
                        text TEXT NOT NULL,
                        status TEXT NOT NULL,
                        confidence REAL,
                        classification TEXT,
                        evidence_chunk_ids_json TEXT NOT NULL,
                        citations_json TEXT NOT NULL,
                        created_at TEXT NOT NULL,
                        updated_at TEXT NOT NULL
                    );
                    CREATE INDEX IF NOT EXISTS assertions_page_idx ON assertions(page_id);
                    CREATE TABLE IF NOT EXISTS objects (
                        object_id TEXT PRIMARY KEY,
                        object_type TEXT NOT NULL,
                        file_path TEXT NOT NULL,
                        title TEXT NOT NULL,
                        status TEXT NOT NULL,
                        sensitivity TEXT,
                        updated_at TEXT NOT NULL,
                        content_hash TEXT NOT NULL
                    );
                    CREATE INDEX IF NOT EXISTS objects_type_idx ON objects(object_type);
                    CREATE TABLE IF NOT EXISTS candidates (
                        candidate_id TEXT PRIMARY KEY,
                        kind TEXT NOT NULL,
                        source_id TEXT NOT NULL,
                        extraction_id TEXT NOT NULL,
                        status TEXT NOT NULL,
                        proposal_id TEXT,
                        confidence REAL NOT NULL
                    );
                    CREATE INDEX IF NOT EXISTS candidates_source_idx ON candidates(source_id);
"#;

const SEARCH_SCHEMA_SQL: &str = r#"
                    CREATE VIRTUAL TABLE IF NOT EXISTS search_fts USING fts5(
                        object_id UNINDEXED,
                        object_type UNINDEXED,
                        title,
                        body,
                        tokenize = 'unicode61 remove_diacritics 2'
                    );
                    CREATE TABLE IF NOT EXISTS search_documents (
                        object_id TEXT PRIMARY KEY,
                        object_type TEXT NOT NULL,
                        title TEXT NOT NULL,
                        sensitivity TEXT NOT NULL,
                        lifecycle_status TEXT NOT NULL,
                        page_id TEXT,
                        source_id TEXT,
                        area_id TEXT,
                        topics_json TEXT NOT NULL,
                        evidence_chunk_ids_json TEXT NOT NULL,
                        updated_at TEXT NOT NULL
                    );
                    CREATE INDEX IF NOT EXISTS search_documents_page_idx ON search_documents(page_id);
                    CREATE INDEX IF NOT EXISTS search_documents_type_idx ON search_documents(object_type);
 "#;

const RELATIONSHIP_SCHEMA_SQL: &str = r#"
                    CREATE TABLE IF NOT EXISTS relationships (
                        relationship_id TEXT PRIMARY KEY,
                        kind TEXT NOT NULL,
                        from_id TEXT NOT NULL,
                        to_id TEXT NOT NULL,
                        relationship_type TEXT NOT NULL,
                        status TEXT NOT NULL,
                        confidence REAL NOT NULL,
                        evidence_assertion_ids_json TEXT NOT NULL,
                        evidence_chunk_ids_json TEXT NOT NULL,
                        created_from_candidate_relationship_id TEXT NOT NULL,
                        source_id TEXT NOT NULL,
                        extraction_id TEXT NOT NULL,
                        created_at TEXT NOT NULL,
                        updated_at TEXT NOT NULL
                    );
                    CREATE INDEX IF NOT EXISTS relationships_from_idx ON relationships(from_id);
                    CREATE INDEX IF NOT EXISTS relationships_to_idx ON relationships(to_id);
                    CREATE INDEX IF NOT EXISTS relationships_candidate_idx ON relationships(created_from_candidate_relationship_id);
 "#;

const QUERY_SCHEMA_SQL: &str = r#"
                    CREATE TABLE IF NOT EXISTS query_runs (
                        run_id TEXT PRIMARY KEY,
                        grant_id TEXT NOT NULL,
                        session_id TEXT,
                        query TEXT NOT NULL,
                        state TEXT NOT NULL,
                        answer_markdown TEXT,
                        insufficient_evidence INTEGER NOT NULL,
                        citations_json TEXT NOT NULL,
                        evidence_bundle_json TEXT NOT NULL,
                        evidence_bundle_sha256 TEXT NOT NULL,
                        attempted_retrieval_json TEXT NOT NULL,
                        prompt_tokens INTEGER NOT NULL DEFAULT 0,
                        completion_tokens INTEGER NOT NULL DEFAULT 0,
                        total_tokens INTEGER NOT NULL DEFAULT 0,
                        error TEXT,
                        created_at TEXT NOT NULL,
                        completed_at TEXT
                    );
                    CREATE INDEX IF NOT EXISTS query_runs_session_idx
                        ON query_runs(session_id, created_at);
                    CREATE TABLE IF NOT EXISTS query_flow_sessions (
                        session_id TEXT PRIMARY KEY,
                        graph_id TEXT NOT NULL,
                        current_task_id TEXT NOT NULL,
                        status_message TEXT,
                        context_json TEXT NOT NULL,
                        version INTEGER NOT NULL
                    );
                    CREATE TABLE IF NOT EXISTS query_tool_invocations (
                        invocation_id TEXT PRIMARY KEY,
                        run_id TEXT NOT NULL REFERENCES query_runs(run_id),
                        sequence_number INTEGER NOT NULL,
                        tool_name TEXT NOT NULL,
                        grant_id TEXT NOT NULL,
                        capability TEXT NOT NULL,
                        authorization_mode TEXT NOT NULL,
                        state TEXT NOT NULL,
                        argument_summary TEXT NOT NULL,
                        result_sha256 TEXT NOT NULL,
                        result_size_bytes INTEGER NOT NULL,
                        duration_ms INTEGER NOT NULL,
                        error TEXT,
                        audited_at TEXT NOT NULL
                    );
                    CREATE INDEX IF NOT EXISTS query_tool_invocations_run_idx
                        ON query_tool_invocations(run_id, sequence_number);
"#;

const FEEDBACK_SCHEMA_SQL: &str = r#"
                    CREATE TABLE IF NOT EXISTS interaction_raws (
                        interaction_id TEXT PRIMARY KEY,
                        run_id TEXT NOT NULL REFERENCES query_runs(run_id),
                        session_id TEXT,
                        feedback_action TEXT NOT NULL,
                        content_sha256 TEXT NOT NULL UNIQUE,
                        record_json TEXT NOT NULL,
                        created_at TEXT NOT NULL
                    );
                    CREATE INDEX IF NOT EXISTS interaction_raws_run_idx
                        ON interaction_raws(run_id, created_at);
                    CREATE TABLE IF NOT EXISTS feedback_extractions (
                        feedback_extraction_id TEXT PRIMARY KEY,
                        interaction_id TEXT NOT NULL REFERENCES interaction_raws(interaction_id),
                        run_id TEXT NOT NULL REFERENCES query_runs(run_id),
                        feedback_action TEXT NOT NULL,
                        model TEXT NOT NULL,
                        prompt_template_id TEXT NOT NULL,
                        prompt_template_sha256 TEXT NOT NULL,
                        prompt_schema_version TEXT NOT NULL,
                        input_sha256 TEXT NOT NULL,
                        output_sha256 TEXT,
                        prompt_tokens INTEGER,
                        completion_tokens INTEGER,
                        total_tokens INTEGER,
                        attempt_count INTEGER NOT NULL,
                        state TEXT NOT NULL,
                        error TEXT,
                        candidate_id TEXT,
                        proposal_id TEXT,
                        scope_warning TEXT,
                        prompt_path TEXT NOT NULL,
                        response_path TEXT NOT NULL,
                        normalized_output_json TEXT,
                        started_at TEXT NOT NULL,
                        completed_at TEXT
                    );
                    CREATE INDEX IF NOT EXISTS feedback_extractions_interaction_idx
                        ON feedback_extractions(interaction_id, started_at);
"#;

const DISPUTE_SCHEMA_SQL: &str = r#"
                    CREATE TABLE IF NOT EXISTS disputes (
                        dispute_id TEXT PRIMARY KEY,
                        document_json TEXT NOT NULL
                    );
"#;

const DEVICE_RESIDENCY_SCHEMA_SQL: &str = r#"
                    CREATE TABLE IF NOT EXISTS device_identity (
                        id INTEGER PRIMARY KEY CHECK (id = 1),
                        device_id TEXT NOT NULL
                    );
                    CREATE TABLE IF NOT EXISTS raw_residency (
                        raw_id TEXT PRIMARY KEY,
                        local_resident INTEGER,
                        local_residency_checked_at TEXT,
                        remote_available INTEGER,
                        remote_checked_at TEXT,
                        restore_requested TEXT,
                        restore_requested_at TEXT,
                        device_id TEXT NOT NULL,
                        sync_state TEXT NOT NULL DEFAULT 'unknown',
                        last_sync_error TEXT
                    );
                    CREATE INDEX IF NOT EXISTS raw_residency_state_idx
                        ON raw_residency(sync_state, restore_requested);
                    CREATE TABLE IF NOT EXISTS git_sync_status (
                        id INTEGER PRIMARY KEY CHECK (id = 1),
                        enabled INTEGER NOT NULL,
                        state TEXT NOT NULL,
                        local_head TEXT,
                        remote_head TEXT,
                        ahead_count INTEGER NOT NULL DEFAULT 0,
                        behind_count INTEGER NOT NULL DEFAULT 0,
                        divergent_paths_json TEXT NOT NULL DEFAULT '[]',
                        backup_branch TEXT,
                        last_checked_at TEXT,
                        last_error TEXT,
                        attempt_count INTEGER NOT NULL DEFAULT 0,
                        next_retry_at TEXT
                    );
"#;

#[derive(Clone)]
pub struct RuntimeStore {
    pub(crate) runtime_home: PathBuf,
    pub(crate) connection: Arc<Mutex<Connection>>,
    device_id: String,
}

impl RuntimeStore {
    pub fn open(runtime_home: &Path) -> Result<Self, ConfigError> {
        std::fs::create_dir_all(runtime_home).map_err(other_error)?;
        let connection = Connection::open(runtime_home.join(DATABASE_FILE)).map_err(other_error)?;
        connection
            .pragma_update(None, "journal_mode", "WAL")
            .map_err(other_error)?;
        connection
            .pragma_update(None, "synchronous", "NORMAL")
            .map_err(other_error)?;
        connection
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(other_error)?;

        let found: i32 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(other_error)?;
        if found == 0 {
            connection
                .execute_batch(&format!(
                    r#"
                    CREATE TABLE schema_metadata (
                        id INTEGER PRIMARY KEY CHECK (id = 1),
                        application_schema_version INTEGER NOT NULL,
                        migration_name TEXT NOT NULL,
                        initialized_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
                    );
                    INSERT INTO schema_metadata
                        (id, application_schema_version, migration_name)
                    VALUES (1, 1, 'create-initial-runtime-index');
                    CREATE TABLE IF NOT EXISTS raws (
                        raw_id TEXT PRIMARY KEY,
                        original_filename TEXT NOT NULL,
                        origin_json TEXT NOT NULL,
                        content_sha256 TEXT NOT NULL UNIQUE,
                        size_bytes INTEGER NOT NULL,
                        captured_at TEXT NOT NULL,
                        lifecycle TEXT NOT NULL,
                        upload_state TEXT NOT NULL,
                        storage_key TEXT NOT NULL,
                        manifest_committed INTEGER NOT NULL DEFAULT 0
                    );
                    CREATE TABLE IF NOT EXISTS ingestion_tasks (
                        task_key TEXT PRIMARY KEY,
                        related_raw_id TEXT NOT NULL,
                        state TEXT NOT NULL,
                        attempt_count INTEGER NOT NULL DEFAULT 0,
                        last_error TEXT,
                        updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
                    );
                    CREATE TABLE IF NOT EXISTS chunk_sets (
                        chunk_set_id TEXT PRIMARY KEY,
                        original_raw_id TEXT NOT NULL,
                        readable_raw_id TEXT NOT NULL,
                        algorithm TEXT NOT NULL,
                        source_sha256 TEXT NOT NULL,
                        created_at TEXT NOT NULL,
                        chunk_count INTEGER NOT NULL
                    );
                    CREATE TABLE IF NOT EXISTS chunks (
                        chunk_id TEXT PRIMARY KEY,
                        chunk_set_id TEXT NOT NULL REFERENCES chunk_sets(chunk_set_id),
                        original_raw_id TEXT NOT NULL,
                        readable_raw_id TEXT NOT NULL,
                        ordinal INTEGER NOT NULL,
                        heading_path_json TEXT NOT NULL,
                        byte_start INTEGER NOT NULL,
                        byte_end INTEGER NOT NULL,
                        content_sha256 TEXT NOT NULL,
                        text TEXT NOT NULL,
                        UNIQUE(chunk_set_id, ordinal)
                    );
                    CREATE INDEX IF NOT EXISTS chunks_chunk_set_idx ON chunks(chunk_set_id, ordinal);
                    CREATE INDEX IF NOT EXISTS chunks_raw_idx ON chunks(original_raw_id);
                    {source_and_extraction_schema}
                    {promotion_schema}
                    {search_schema}
                    {relationship_schema}
                    {query_schema}
                    {feedback_schema}
                    {dispute_schema}
                    {device_residency_schema}
                    PRAGMA user_version = 11;
                    "#,
                    source_and_extraction_schema = SOURCE_AND_EXTRACTION_SCHEMA_SQL,
                    promotion_schema = PROMOTION_SCHEMA_SQL,
                    search_schema = SEARCH_SCHEMA_SQL,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                    query_schema = QUERY_SCHEMA_SQL,
                    feedback_schema = FEEDBACK_SCHEMA_SQL,
                    dispute_schema = DISPUTE_SCHEMA_SQL,
                    device_residency_schema = DEVICE_RESIDENCY_SCHEMA_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 1 || found == 2 {
            let has_origin_json: bool = connection
                .prepare("PRAGMA table_info(raws)")
                .map_err(other_error)?
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(other_error)?
                .filter_map(Result::ok)
                .any(|name| name == "origin_json");
            if !has_origin_json {
                connection.execute(
                    "ALTER TABLE raws ADD COLUMN origin_json TEXT NOT NULL DEFAULT '{\"type\":\"obsidian_clip\",\"local_relative_path\":null}'",
                    [],
                )
                .map_err(other_error)?;
            }
            connection
                .execute_batch(&format!(
                    r#"
                    CREATE TABLE IF NOT EXISTS chunk_sets (
                        chunk_set_id TEXT PRIMARY KEY,
                        original_raw_id TEXT NOT NULL,
                        readable_raw_id TEXT NOT NULL,
                        algorithm TEXT NOT NULL,
                        source_sha256 TEXT NOT NULL,
                        created_at TEXT NOT NULL,
                        chunk_count INTEGER NOT NULL
                    );
                    CREATE TABLE IF NOT EXISTS chunks (
                        chunk_id TEXT PRIMARY KEY,
                        chunk_set_id TEXT NOT NULL REFERENCES chunk_sets(chunk_set_id),
                        original_raw_id TEXT NOT NULL,
                        readable_raw_id TEXT NOT NULL,
                        ordinal INTEGER NOT NULL,
                        heading_path_json TEXT NOT NULL,
                        byte_start INTEGER NOT NULL,
                        byte_end INTEGER NOT NULL,
                        content_sha256 TEXT NOT NULL,
                        text TEXT NOT NULL,
                        UNIQUE(chunk_set_id, ordinal)
                    );
                    CREATE INDEX IF NOT EXISTS chunks_chunk_set_idx ON chunks(chunk_set_id, ordinal);
                    CREATE INDEX IF NOT EXISTS chunks_raw_idx ON chunks(original_raw_id);
                    {source_and_extraction_schema}
                    {promotion_schema}
                    {search_schema}
                    {relationship_schema}
                    {query_schema}
                    {feedback_schema}
                    {dispute_schema}
                    {device_residency_schema}
                    PRAGMA user_version = 11;
                    "#,
                    source_and_extraction_schema = SOURCE_AND_EXTRACTION_SCHEMA_SQL,
                    promotion_schema = PROMOTION_SCHEMA_SQL,
                    search_schema = SEARCH_SCHEMA_SQL,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                    query_schema = QUERY_SCHEMA_SQL,
                    feedback_schema = FEEDBACK_SCHEMA_SQL,
                    dispute_schema = DISPUTE_SCHEMA_SQL,
                    device_residency_schema = DEVICE_RESIDENCY_SCHEMA_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 3 {
            connection
                .execute_batch(&format!(
                    r#"
                    ALTER TABLE sources ADD COLUMN candidate_area_hints_json TEXT NOT NULL DEFAULT '[]';
                    ALTER TABLE sources ADD COLUMN candidate_topic_hints_json TEXT NOT NULL DEFAULT '[]';
                    {area_columns}
                    {promotion_schema}
                    {search_schema}
                    {relationship_schema}
                    {query_schema}
                    {feedback_schema}
                    PRAGMA user_version = 9;
                    "#,
                    promotion_schema = PROMOTION_SCHEMA_SQL,
                    search_schema = SEARCH_SCHEMA_SQL,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                    query_schema = QUERY_SCHEMA_SQL,
                    feedback_schema = FEEDBACK_SCHEMA_SQL,
                    area_columns = AREA_CLASSIFICATION_COLUMNS_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 4 {
            connection
                .execute_batch(&format!(
                    r#"
                    ALTER TABLE sources ADD COLUMN sensitivity TEXT NOT NULL DEFAULT 'local-only';
                    ALTER TABLE sources ADD COLUMN candidate_area_hints_json TEXT NOT NULL DEFAULT '[]';
                    ALTER TABLE sources ADD COLUMN candidate_topic_hints_json TEXT NOT NULL DEFAULT '[]';
                    {area_columns}
                    {search_schema}
                    {relationship_schema}
                    {query_schema}
                    {feedback_schema}
                    PRAGMA user_version = 9;
                    "#,
                    search_schema = SEARCH_SCHEMA_SQL,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                    query_schema = QUERY_SCHEMA_SQL,
                    feedback_schema = FEEDBACK_SCHEMA_SQL,
                    area_columns = AREA_CLASSIFICATION_COLUMNS_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 5 {
            connection
                .execute_batch(&format!(
                    r#"
                    ALTER TABLE sources ADD COLUMN candidate_area_hints_json TEXT NOT NULL DEFAULT '[]';
                    ALTER TABLE sources ADD COLUMN candidate_topic_hints_json TEXT NOT NULL DEFAULT '[]';
                    {area_columns}
                    {relationship_schema}
                    {query_schema}
                    {feedback_schema}
                    PRAGMA user_version = 9;
                    "#,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                    query_schema = QUERY_SCHEMA_SQL,
                    feedback_schema = FEEDBACK_SCHEMA_SQL,
                    area_columns = AREA_CLASSIFICATION_COLUMNS_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 6 {
            connection
                .execute_batch(&format!(
                    r#"
                    ALTER TABLE sources ADD COLUMN candidate_area_hints_json TEXT NOT NULL DEFAULT '[]';
                    ALTER TABLE sources ADD COLUMN candidate_topic_hints_json TEXT NOT NULL DEFAULT '[]';
                    {area_columns}
                    {query_schema}
                    {feedback_schema}
                    PRAGMA user_version = 9;
                    "#,
                    query_schema = QUERY_SCHEMA_SQL,
                    feedback_schema = FEEDBACK_SCHEMA_SQL,
                    area_columns = AREA_CLASSIFICATION_COLUMNS_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 7 {
            connection
                .execute_batch(&format!(
                    "{FEEDBACK_SCHEMA_SQL}\nALTER TABLE sources ADD COLUMN candidate_area_hints_json TEXT NOT NULL DEFAULT '[]';\nALTER TABLE sources ADD COLUMN candidate_topic_hints_json TEXT NOT NULL DEFAULT '[]';{area_columns}"
                    ,
                    area_columns = AREA_CLASSIFICATION_COLUMNS_SQL
                ))
                .map_err(other_error)?;
            connection
                .execute(
                    "UPDATE schema_metadata
                     SET application_schema_version = 9, migration_name = 'add-governed-feedback'
                     WHERE id = 1",
                    [],
                )
                .map_err(other_error)?;
            connection
                .execute("PRAGMA user_version = 9", [])
                .map_err(other_error)?;
        } else if found == 8 {
            connection
                .execute_batch(
                    "ALTER TABLE sources ADD COLUMN candidate_area_hints_json TEXT NOT NULL DEFAULT '[]';\
                     ALTER TABLE sources ADD COLUMN candidate_topic_hints_json TEXT NOT NULL DEFAULT '[]';\
                     ALTER TABLE sources ADD COLUMN primary_area_id TEXT;\
                     ALTER TABLE sources ADD COLUMN topics_json TEXT NOT NULL DEFAULT '[]';",
                )
                .map_err(other_error)?;
            connection
                .execute(
                    "UPDATE schema_metadata
                     SET application_schema_version = 9, migration_name = 'add-area-hints'
                     WHERE id = 1",
                    [],
                )
                .map_err(other_error)?;
            connection
                .execute("PRAGMA user_version = 9", [])
                .map_err(other_error)?;
        } else if found != 9 && found != RUNTIME_SCHEMA_VERSION {
            return Err(ConfigError::Other(anyhow::anyhow!(
                "runtime schema version {found} is incompatible; migrate or rebuild the runtime index"
            )));
        }

        let current: i32 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(other_error)?;
        if current < RUNTIME_SCHEMA_VERSION {
            connection
                .execute_batch(DISPUTE_SCHEMA_SQL)
                .map_err(other_error)?;
            connection
                .execute_batch(DEVICE_RESIDENCY_SCHEMA_SQL)
                .map_err(other_error)?;
            connection
                .execute(
                    "UPDATE schema_metadata
                     SET application_schema_version = ?1, migration_name = 'add-dispute-projections'
                     WHERE id = 1",
                    [RUNTIME_SCHEMA_VERSION],
                )
                .map_err(other_error)?;
            connection
                .execute("PRAGMA user_version = ?1", [RUNTIME_SCHEMA_VERSION])
                .map_err(other_error)?;
        }

        let device_id = ensure_device_identity(runtime_home)?;
        Ok(Self {
            runtime_home: runtime_home.to_path_buf(),
            connection: Arc::new(Mutex::new(connection)),
            device_id,
        })
    }

    pub fn schema_version(&self) -> Result<i32, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(other_error)
    }

    pub fn status(&self, daemon_id: &str) -> Result<RuntimeStatus, ConfigError> {
        let index_ready: bool = {
            let connection = self.connection.lock().map_err(|_| lock_error())?;
            connection
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM schema_metadata WHERE id = 1)",
                    [],
                    |row| row.get(0),
                )
                .map_err(other_error)?
        };
        Ok(RuntimeStatus {
            schema_version: self.schema_version()?,
            daemon_id: daemon_id.to_string(),
            runtime_home: self.runtime_home.to_string_lossy().into_owned(),
            index_ready: index_ready && self.schema_version()? == RUNTIME_SCHEMA_VERSION,
        })
    }

    pub fn device_id(&self) -> Result<String, ConfigError> {
        Ok(self.device_id.clone())
    }
}

impl RuntimeStore {
    pub fn reset_projections(&self) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute_batch(
                "DELETE FROM proposals; DELETE FROM assertions; DELETE FROM objects; DELETE FROM search_documents; DELETE FROM search_fts; DELETE FROM candidates; DELETE FROM disputes; DELETE FROM extraction_records; DELETE FROM sources; DELETE FROM chunks; DELETE FROM chunk_sets; DELETE FROM ingestion_tasks; DELETE FROM raws;",
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn reset_residency_projections(&self) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute_batch("DELETE FROM raw_residency; DELETE FROM git_sync_status;")
            .map_err(other_error)?;
        Ok(())
    }

    pub fn save_raw_residency(&self, record: &RawResidencyRecord) -> Result<(), ConfigError> {
        validate_device_identity(&record.device_id)?;
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO raw_residency (
                    raw_id, local_resident, local_residency_checked_at, remote_available,
                    remote_checked_at, restore_requested, restore_requested_at, device_id,
                    sync_state, last_sync_error
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                ON CONFLICT(raw_id) DO UPDATE SET
                    local_resident = excluded.local_resident,
                    local_residency_checked_at = excluded.local_residency_checked_at,
                    remote_available = excluded.remote_available,
                    remote_checked_at = excluded.remote_checked_at,
                    restore_requested = excluded.restore_requested,
                    restore_requested_at = excluded.restore_requested_at,
                    device_id = excluded.device_id,
                    sync_state = excluded.sync_state,
                    last_sync_error = excluded.last_sync_error",
                rusqlite::params![
                    record.raw_id,
                    record.local_resident,
                    record.local_residency_checked_at,
                    record.remote_available,
                    record.remote_checked_at,
                    record.restore_requested,
                    record.restore_requested_at,
                    record.device_id,
                    record.sync_state,
                    record.last_sync_error,
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn raw_residency(&self, raw_id: &str) -> Result<Option<RawResidencyRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT raw_id, local_resident, local_residency_checked_at, remote_available,
                        remote_checked_at, restore_requested, restore_requested_at, device_id,
                        sync_state, last_sync_error
                 FROM raw_residency WHERE raw_id = ?1",
                [raw_id],
                residency_from_row,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn list_raw_residency(&self) -> Result<Vec<RawResidencyRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare(
                "SELECT raw_id, local_resident, local_residency_checked_at, remote_available,
                        remote_checked_at, restore_requested, restore_requested_at, device_id,
                        sync_state, last_sync_error
                 FROM raw_residency ORDER BY raw_id",
            )
            .map_err(other_error)?;
        let records = statement
            .query_map([], residency_from_row)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)?;
        Ok(records)
    }

    pub fn save_git_sync_status(&self, status: &GitSyncStatus) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let divergent_paths =
            serde_json::to_string(&status.divergent_paths).map_err(other_error)?;
        connection
            .execute(
                "INSERT INTO git_sync_status (
                    id, enabled, state, local_head, remote_head, ahead_count, behind_count,
                    divergent_paths_json, backup_branch, last_checked_at, last_error,
                    attempt_count, next_retry_at
                ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                ON CONFLICT(id) DO UPDATE SET
                    enabled = excluded.enabled, state = excluded.state,
                    local_head = excluded.local_head, remote_head = excluded.remote_head,
                    ahead_count = excluded.ahead_count, behind_count = excluded.behind_count,
                    divergent_paths_json = excluded.divergent_paths_json,
                    backup_branch = excluded.backup_branch,
                    last_checked_at = excluded.last_checked_at,
                    last_error = excluded.last_error,
                    attempt_count = excluded.attempt_count,
                    next_retry_at = excluded.next_retry_at",
                rusqlite::params![
                    status.enabled,
                    status.state,
                    status.local_head,
                    status.remote_head,
                    status.ahead_count,
                    status.behind_count,
                    divergent_paths,
                    status.backup_branch,
                    status.last_checked_at,
                    status.last_error,
                    status.attempt_count,
                    status.next_retry_at,
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn git_sync_status(&self) -> Result<Option<GitSyncStatus>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT enabled, state, local_head, remote_head, ahead_count, behind_count,
                        divergent_paths_json, backup_branch, last_checked_at, last_error,
                        attempt_count, next_retry_at
                 FROM git_sync_status WHERE id = 1",
                [],
                |row| {
                    let divergent_paths_json: String = row.get(6)?;
                    Ok(GitSyncStatus {
                        enabled: row.get(0)?,
                        state: row.get(1)?,
                        local_head: row.get(2)?,
                        remote_head: row.get(3)?,
                        ahead_count: row.get(4)?,
                        behind_count: row.get(5)?,
                        divergent_paths: serde_json::from_str(&divergent_paths_json).map_err(
                            |error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)),
                        )?,
                        backup_branch: row.get(7)?,
                        last_checked_at: row.get(8)?,
                        last_error: row.get(9)?,
                        attempt_count: row.get(10)?,
                        next_retry_at: row.get(11)?,
                    })
                },
            )
            .optional()
            .map_err(other_error)
    }
}

fn residency_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawResidencyRecord> {
    Ok(RawResidencyRecord {
        raw_id: row.get(0)?,
        local_resident: row.get(1)?,
        local_residency_checked_at: row.get(2)?,
        remote_available: row.get(3)?,
        remote_checked_at: row.get(4)?,
        restore_requested: row.get(5)?,
        restore_requested_at: row.get(6)?,
        device_id: row.get(7)?,
        sync_state: row.get(8)?,
        last_sync_error: row.get(9)?,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RawResidencyRecord {
    pub raw_id: String,
    pub local_resident: Option<bool>,
    pub local_residency_checked_at: Option<String>,
    pub remote_available: Option<bool>,
    pub remote_checked_at: Option<String>,
    pub restore_requested: Option<String>,
    pub restore_requested_at: Option<String>,
    pub device_id: String,
    pub sync_state: String,
    pub last_sync_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GitSyncStatus {
    pub enabled: bool,
    pub state: String,
    pub local_head: Option<String>,
    pub remote_head: Option<String>,
    pub ahead_count: u64,
    pub behind_count: u64,
    pub divergent_paths: Vec<String>,
    pub backup_branch: Option<String>,
    pub last_checked_at: Option<String>,
    pub last_error: Option<String>,
    pub attempt_count: u64,
    pub next_retry_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RawRecord {
    pub raw_id: String,
    pub original_filename: String,
    pub origin: RawOrigin,
    pub content_sha256: String,
    pub size_bytes: u64,
    pub captured_at: String,
    pub lifecycle: String,
    pub upload_state: String,
    pub storage_key: String,
    pub deduplication_state: String,
    pub manifest_committed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RawOrigin {
    #[serde(rename = "type")]
    pub kind: String,
    pub local_relative_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskRecord {
    pub task_key: String,
    pub related_raw_id: String,
    pub state: String,
    pub attempt_count: u32,
    pub last_error: Option<String>,
    pub updated_at: String,
}

impl RuntimeStore {
    pub fn find_raw_by_hash(&self, content_sha256: &str) -> Result<Option<RawRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT raw_id, original_filename, origin_json, content_sha256, size_bytes, captured_at, lifecycle, upload_state, storage_key, manifest_committed FROM raws WHERE content_sha256 = ?1",
                [content_sha256],
                map_raw,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn list_raws(&self) -> Result<Vec<RawRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection.prepare("SELECT raw_id, original_filename, origin_json, content_sha256, size_bytes, captured_at, lifecycle, upload_state, storage_key, manifest_committed FROM raws ORDER BY captured_at, raw_id").map_err(other_error)?;
        let rows = statement
            .query_map([], map_raw)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)?;
        Ok(rows)
    }

    pub fn get_raw(&self, raw_id: &str) -> Result<Option<RawRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection.query_row(
            "SELECT raw_id, original_filename, origin_json, content_sha256, size_bytes, captured_at, lifecycle, upload_state, storage_key, manifest_committed FROM raws WHERE raw_id = ?1",
            [raw_id], map_raw,
        ).optional().map_err(other_error)
    }

    pub fn upsert_authoritative_raw(&self, raw: &RawRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let origin = serde_json::to_string(&raw.origin).map_err(other_error)?;
        connection
            .execute(
                "INSERT INTO raws (raw_id, original_filename, origin_json, content_sha256, size_bytes, captured_at, lifecycle, upload_state, storage_key, manifest_committed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(raw_id) DO UPDATE SET
                   original_filename = excluded.original_filename,
                   origin_json = excluded.origin_json,
                   size_bytes = excluded.size_bytes,
                   captured_at = excluded.captured_at,
                   lifecycle = excluded.lifecycle,
                   upload_state = excluded.upload_state,
                   storage_key = excluded.storage_key,
                   manifest_committed = excluded.manifest_committed",
                rusqlite::params![
                    raw.raw_id,
                    raw.original_filename,
                    origin,
                    raw.content_sha256,
                    raw.size_bytes,
                    raw.captured_at,
                    raw.lifecycle,
                    raw.upload_state,
                    raw.storage_key,
                    raw.manifest_committed
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn mark_manifest_committed(&self, raw_id: &str) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection.execute(
            "UPDATE raws SET upload_state = 'uploaded', manifest_committed = 1 WHERE raw_id = ?1",
            [raw_id],
        ).map_err(other_error)?;
        Ok(())
    }

    pub fn upsert_task(&self, task_key: &str, raw_id: &str) -> Result<TaskRecord, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection.execute(
            "INSERT OR IGNORE INTO ingestion_tasks (task_key, related_raw_id, state) VALUES (?1, ?2, 'pending')",
            [task_key, raw_id],
        ).map_err(other_error)?;
        connection.query_row(
            "SELECT task_key, related_raw_id, state, attempt_count, last_error, updated_at FROM ingestion_tasks WHERE task_key = ?1",
            [task_key], map_task,
        ).map_err(other_error)
    }

    pub fn begin_task_attempt(&self, task_key: &str, state: &str) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection.execute(
            "UPDATE ingestion_tasks SET state = ?2, attempt_count = attempt_count + 1, last_error = NULL, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE task_key = ?1",
            [task_key, state],
        ).map_err(other_error)?;
        Ok(())
    }

    pub fn record_task_result(
        &self,
        task_key: &str,
        raw_id: &str,
        state: &str,
        error: Option<&str>,
    ) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection.execute(
            "INSERT INTO ingestion_tasks (task_key, related_raw_id, state, attempt_count, last_error, updated_at) VALUES (?1, ?2, ?3, 0, ?4, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) ON CONFLICT(task_key) DO UPDATE SET related_raw_id = excluded.related_raw_id, state = excluded.state, last_error = excluded.last_error, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')",
            rusqlite::params![task_key, raw_id, state, error],
        ).map_err(other_error)?;
        Ok(())
    }

    pub fn list_tasks(&self) -> Result<Vec<TaskRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection.prepare("SELECT task_key, related_raw_id, state, attempt_count, last_error, updated_at FROM ingestion_tasks ORDER BY updated_at, task_key").map_err(other_error)?;
        let rows = statement
            .query_map([], map_task)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)?;
        Ok(rows)
    }

    pub fn reset_task_for_replay(&self, raw_id: &str) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection.execute(
            "UPDATE ingestion_tasks SET state = 'pending', attempt_count = 0, last_error = NULL, updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now') WHERE related_raw_id = ?1",
            [raw_id],
        ).map_err(other_error)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueryAttemptedRetrieval {
    pub object_ids: Vec<String>,
    pub session_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct QueryFlowSession {
    pub graph_id: String,
    pub current_task_id: String,
    pub status_message: Option<String>,
    pub context_json: String,
    pub version: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InteractionRaw {
    pub interaction_id: String,
    pub run_id: String,
    pub session_id: Option<String>,
    pub question: String,
    pub answer_markdown: Option<String>,
    pub feedback_action: String,
    pub feedback_text: String,
    pub citations: Vec<QueryCitation>,
    pub evidence_bundle_sha256: String,
    pub content_sha256: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FeedbackExtraction {
    pub feedback_extraction_id: String,
    pub interaction_id: String,
    pub run_id: String,
    pub feedback_action: String,
    pub model: String,
    pub prompt_template_id: String,
    pub prompt_template_sha256: String,
    pub prompt_schema_version: String,
    pub input_sha256: String,
    pub output_sha256: Option<String>,
    pub usage: Option<crate::extraction::ModelUsage>,
    pub attempt_count: u32,
    pub state: String,
    pub error: Option<String>,
    pub candidate_id: Option<String>,
    pub proposal_id: Option<String>,
    pub scope_warning: Option<String>,
    pub prompt_path: String,
    pub response_path: String,
    pub normalized_output_json: Option<String>,
    pub started_at: String,
    pub completed_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueryTokenUsage {
    pub prompt_tokens: u32,
    pub completion_tokens: u32,
    pub total_tokens: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QueryToolInvocation {
    pub invocation_id: String,
    pub run_id: String,
    pub sequence_number: usize,
    pub tool_name: String,
    pub grant_id: String,
    pub capability: String,
    pub authorization_mode: String,
    pub state: String,
    pub argument_summary: String,
    pub result_sha256: String,
    pub result_size_bytes: usize,
    pub duration_ms: u128,
    pub error: Option<String>,
    pub audited_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QueryCitation {
    pub citation_id: usize,
    pub assertion_id: String,
    pub chunk_id: String,
    pub chunk_set_id: String,
    pub chunk_sha256: String,
    pub source_id: String,
    pub original_raw_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueryRunRecord {
    pub run_id: String,
    pub grant_id: String,
    pub session_id: Option<String>,
    pub query: String,
    pub state: String,
    pub answer_markdown: Option<String>,
    pub insufficient_evidence: bool,
    pub citations: Vec<QueryCitation>,
    pub evidence_bundle: Vec<Value>,
    pub evidence_bundle_sha256: String,
    pub attempted_retrieval: QueryAttemptedRetrieval,
    pub token_usage: QueryTokenUsage,
    pub error: Option<String>,
    pub created_at: String,
    pub completed_at: Option<String>,
    pub tool_invocations: Vec<QueryToolInvocation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SaveQueryRunRecord {
    pub run_id: String,
    pub grant_id: String,
    pub session_id: Option<String>,
    pub query: String,
    pub state: String,
    pub answer_markdown: Option<String>,
    pub insufficient_evidence: bool,
    pub citations: Vec<QueryCitation>,
    pub evidence_bundle: Vec<Value>,
    pub evidence_bundle_sha256: String,
    pub attempted_retrieval: QueryAttemptedRetrieval,
    pub token_usage: QueryTokenUsage,
    pub error: Option<String>,
    pub created_at: String,
    pub completed_at: Option<String>,
}

impl RuntimeStore {
    fn map_query_run(
        row: &rusqlite::Row<'_>,
        tool_invocations: Vec<QueryToolInvocation>,
    ) -> rusqlite::Result<QueryRunRecord> {
        let citations: String = row.get(6)?;
        let evidence_bundle: String = row.get(7)?;
        let attempted_retrieval: String = row.get(9)?;
        Ok(QueryRunRecord {
            run_id: row.get(0)?,
            grant_id: row.get(16)?,
            session_id: row.get(1)?,
            query: row.get(2)?,
            state: row.get(3)?,
            answer_markdown: row.get(4)?,
            insufficient_evidence: row.get::<_, i64>(5)? != 0,
            citations: serde_json::from_str(&citations).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    6,
                    rusqlite::types::Type::Text,
                    error.into(),
                )
            })?,
            evidence_bundle: serde_json::from_str(&evidence_bundle).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    7,
                    rusqlite::types::Type::Text,
                    error.into(),
                )
            })?,
            evidence_bundle_sha256: row.get(8)?,
            attempted_retrieval: serde_json::from_str(&attempted_retrieval).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    9,
                    rusqlite::types::Type::Text,
                    error.into(),
                )
            })?,
            token_usage: QueryTokenUsage {
                prompt_tokens: row.get(10)?,
                completion_tokens: row.get(11)?,
                total_tokens: row.get(12)?,
            },
            error: row.get(13)?,
            created_at: row.get(14)?,
            completed_at: row.get(15)?,
            tool_invocations,
        })
    }

    pub fn save_query_run(&self, record: &SaveQueryRunRecord) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO query_runs (
                    grant_id, run_id, session_id, query, state, answer_markdown, insufficient_evidence,
                    citations_json, evidence_bundle_json, evidence_bundle_sha256,
                    attempted_retrieval_json, prompt_tokens, completion_tokens, total_tokens,
                    error, created_at, completed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                 ON CONFLICT(run_id) DO UPDATE SET
                    grant_id = excluded.grant_id,
                    session_id = excluded.session_id,
                    query = excluded.query,
                    state = excluded.state,
                    answer_markdown = excluded.answer_markdown,
                    insufficient_evidence = excluded.insufficient_evidence,
                    citations_json = excluded.citations_json,
                    evidence_bundle_json = excluded.evidence_bundle_json,
                    evidence_bundle_sha256 = excluded.evidence_bundle_sha256,
                    attempted_retrieval_json = excluded.attempted_retrieval_json,
                    prompt_tokens = excluded.prompt_tokens,
                    completion_tokens = excluded.completion_tokens,
                    total_tokens = excluded.total_tokens,
                    error = excluded.error,
                    completed_at = excluded.completed_at",
                rusqlite::params![
                    record.grant_id,
                    record.run_id,
                    record.session_id,
                    record.query,
                    record.state,
                    record.answer_markdown,
                    record.insufficient_evidence,
                    serde_json::to_string(&record.citations).map_err(other_error)?,
                    serde_json::to_string(&record.evidence_bundle).map_err(other_error)?,
                    record.evidence_bundle_sha256,
                    serde_json::to_string(&record.attempted_retrieval).map_err(other_error)?,
                    record.token_usage.prompt_tokens,
                    record.token_usage.completion_tokens,
                    record.token_usage.total_tokens,
                    record.error,
                    record.created_at,
                    record.completed_at
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn append_query_tool_invocation(
        &self,
        invocation: &QueryToolInvocation,
    ) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO query_tool_invocations (
                    invocation_id, run_id, sequence_number, tool_name, state, argument_summary,
                    result_sha256, result_size_bytes, duration_ms, error, audited_at,
                    grant_id, capability, authorization_mode
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                rusqlite::params![
                    invocation.invocation_id,
                    invocation.run_id,
                    invocation.sequence_number as i64,
                    invocation.tool_name,
                    invocation.state,
                    invocation.argument_summary,
                    invocation.result_sha256,
                    invocation.result_size_bytes as i64,
                    invocation.duration_ms as i64,
                    invocation.error,
                    invocation.audited_at,
                    invocation.grant_id,
                    invocation.capability,
                    invocation.authorization_mode
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_query_run(&self, run_id: &str) -> Result<Option<QueryRunRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let record = connection
            .query_row(
                "SELECT run_id, session_id, query, state, answer_markdown, insufficient_evidence, citations_json,
                        evidence_bundle_json, evidence_bundle_sha256, attempted_retrieval_json,
                        prompt_tokens, completion_tokens, total_tokens, error, created_at, completed_at,
                        grant_id
                 FROM query_runs WHERE run_id = ?1",
                [run_id],
                |row| Self::map_query_run(row, Vec::new()),
            )
            .optional()
            .map_err(other_error)?;
        let Some(mut record) = record else {
            return Ok(None);
        };
        record.tool_invocations = {
            let mut statement = connection
                .prepare(
                    "SELECT invocation_id, run_id, sequence_number, tool_name, state, argument_summary,
                            result_sha256, result_size_bytes, duration_ms, error, audited_at,
                            grant_id, capability, authorization_mode
                     FROM query_tool_invocations WHERE run_id = ?1 ORDER BY sequence_number",
                )
                .map_err(other_error)?;
            statement
                .query_map([run_id], |row| {
                    Ok(QueryToolInvocation {
                        invocation_id: row.get(0)?,
                        run_id: row.get(1)?,
                        sequence_number: row.get::<_, i64>(2)?.max(0) as usize,
                        tool_name: row.get(3)?,
                        grant_id: row.get(11)?,
                        capability: row.get(12)?,
                        authorization_mode: row.get(13)?,
                        state: row.get(4)?,
                        argument_summary: row.get(5)?,
                        result_sha256: row.get(6)?,
                        result_size_bytes: row.get::<_, i64>(7)?.max(0) as usize,
                        duration_ms: row.get::<_, i64>(8)?.max(0) as u128,
                        error: row.get(9)?,
                        audited_at: row.get(10)?,
                    })
                })
                .map_err(other_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(other_error)?
        };
        Ok(Some(record))
    }

    pub fn list_query_runs_for_session(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<QueryRunRecord>, ConfigError> {
        let mut ids: Vec<String> = {
            let connection = self.connection.lock().map_err(|_| lock_error())?;
            let mut statement = connection
                .prepare(
                    "SELECT run_id FROM query_runs WHERE session_id = ?1
                     ORDER BY created_at DESC, run_id DESC LIMIT ?2",
                )
                .map_err(other_error)?;
            statement
                .query_map(rusqlite::params![session_id, limit.max(1) as i64], |row| {
                    row.get(0)
                })
                .map_err(other_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(other_error)?
        };
        let mut records = Vec::new();
        ids.reverse();
        for run_id in ids {
            if let Some(record) = self.get_query_run(&run_id)? {
                records.push(record);
            }
        }
        Ok(records)
    }

    pub fn save_query_flow_session(
        &self,
        session_id: &str,
        graph_id: &str,
        current_task_id: &str,
        status_message: Option<&str>,
        context_json: &str,
        version: u64,
    ) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "INSERT INTO query_flow_sessions (
                    session_id, graph_id, current_task_id, status_message, context_json, version
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(session_id) DO UPDATE SET
                    graph_id = excluded.graph_id,
                    current_task_id = excluded.current_task_id,
                    status_message = excluded.status_message,
                    context_json = excluded.context_json,
                    version = excluded.version",
                rusqlite::params![
                    session_id,
                    graph_id,
                    current_task_id,
                    status_message,
                    context_json,
                    version as i64
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_query_flow_session(
        &self,
        session_id: &str,
    ) -> Result<Option<QueryFlowSession>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT graph_id, current_task_id, status_message, context_json, version
                 FROM query_flow_sessions WHERE session_id = ?1",
                [session_id],
                |row| {
                    Ok(QueryFlowSession {
                        graph_id: row.get(0)?,
                        current_task_id: row.get(1)?,
                        status_message: row.get(2)?,
                        context_json: row.get(3)?,
                        version: row.get::<_, i64>(4)?.max(0) as u64,
                    })
                },
            )
            .optional()
            .map_err(other_error)
    }

    pub fn delete_query_flow_session(&self, session_id: &str) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute(
                "DELETE FROM query_flow_sessions WHERE session_id = ?1",
                [session_id],
            )
            .map_err(other_error)?;
        Ok(())
    }
}

impl RuntimeStore {
    pub fn save_interaction_raw(&self, record: &InteractionRaw) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let record_json = serde_json::to_string(record).map_err(other_error)?;
        connection
            .execute(
                "INSERT INTO interaction_raws (
                    interaction_id, run_id, session_id, feedback_action, content_sha256,
                    record_json, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    record.interaction_id,
                    record.run_id,
                    record.session_id,
                    record.feedback_action,
                    record.content_sha256,
                    record_json,
                    record.created_at,
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_interaction_raw(
        &self,
        interaction_id: &str,
    ) -> Result<Option<InteractionRaw>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let record_json: Option<String> = connection
            .query_row(
                "SELECT record_json FROM interaction_raws WHERE interaction_id = ?1",
                [interaction_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(other_error)?;
        match record_json {
            Some(record_json) => serde_json::from_str(&record_json).map_err(other_error),
            None => Ok(None),
        }
    }

    pub fn list_interaction_raws_for_run(
        &self,
        run_id: &str,
    ) -> Result<Vec<InteractionRaw>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare(
                "SELECT record_json FROM interaction_raws
                 WHERE run_id = ?1 ORDER BY created_at, interaction_id",
            )
            .map_err(other_error)?;
        let records = statement
            .query_map([run_id], |row| row.get::<_, String>(0))
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)?;
        records
            .iter()
            .map(|record_json| serde_json::from_str(record_json).map_err(other_error))
            .collect()
    }

    pub fn save_feedback_extraction(&self, record: &FeedbackExtraction) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let usage = record.usage;
        connection
            .execute(
                "INSERT INTO feedback_extractions (
                    feedback_extraction_id, interaction_id, run_id, feedback_action, model,
                    prompt_template_id, prompt_template_sha256, prompt_schema_version,
                    input_sha256, output_sha256, prompt_tokens, completion_tokens, total_tokens,
                    attempt_count, state, error, candidate_id, proposal_id, scope_warning,
                    prompt_path, response_path, normalized_output_json, started_at, completed_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
                           ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)
                 ON CONFLICT(feedback_extraction_id) DO UPDATE SET
                    output_sha256 = excluded.output_sha256,
                    prompt_tokens = excluded.prompt_tokens,
                    completion_tokens = excluded.completion_tokens,
                    total_tokens = excluded.total_tokens,
                    attempt_count = excluded.attempt_count,
                    state = excluded.state,
                    error = excluded.error,
                    candidate_id = excluded.candidate_id,
                    proposal_id = excluded.proposal_id,
                    scope_warning = excluded.scope_warning,
                    normalized_output_json = excluded.normalized_output_json,
                    completed_at = excluded.completed_at",
                rusqlite::params![
                    record.feedback_extraction_id,
                    record.interaction_id,
                    record.run_id,
                    record.feedback_action,
                    record.model,
                    record.prompt_template_id,
                    record.prompt_template_sha256,
                    record.prompt_schema_version,
                    record.input_sha256,
                    record.output_sha256,
                    usage.map(|usage| usage.prompt_tokens),
                    usage.map(|usage| usage.completion_tokens),
                    usage.map(|usage| usage.total_tokens),
                    record.attempt_count,
                    record.state,
                    record.error,
                    record.candidate_id,
                    record.proposal_id,
                    record.scope_warning,
                    record.prompt_path,
                    record.response_path,
                    record.normalized_output_json,
                    record.started_at,
                    record.completed_at,
                ],
            )
            .map_err(other_error)?;
        Ok(())
    }

    pub fn get_feedback_extraction(
        &self,
        feedback_extraction_id: &str,
    ) -> Result<Option<FeedbackExtraction>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT feedback_extraction_id, interaction_id, run_id, feedback_action, model,
                        prompt_template_id, prompt_template_sha256, prompt_schema_version,
                        input_sha256, output_sha256, prompt_tokens, completion_tokens, total_tokens,
                        attempt_count, state, error, candidate_id, proposal_id, scope_warning,
                        prompt_path, response_path, normalized_output_json, started_at, completed_at
                 FROM feedback_extractions WHERE feedback_extraction_id = ?1",
                [feedback_extraction_id],
                map_feedback_extraction,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn list_feedback_extractions_for_run(
        &self,
        run_id: &str,
    ) -> Result<Vec<FeedbackExtraction>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare(
                "SELECT feedback_extraction_id, interaction_id, run_id, feedback_action, model,
                        prompt_template_id, prompt_template_sha256, prompt_schema_version,
                        input_sha256, output_sha256, prompt_tokens, completion_tokens, total_tokens,
                        attempt_count, state, error, candidate_id, proposal_id, scope_warning,
                        prompt_path, response_path, normalized_output_json, started_at, completed_at
                 FROM feedback_extractions WHERE run_id = ?1
                 ORDER BY started_at, feedback_extraction_id",
            )
            .map_err(other_error)?;
        let records = statement
            .query_map([run_id], map_feedback_extraction)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)?;
        Ok(records)
    }
}

fn map_feedback_extraction(row: &rusqlite::Row<'_>) -> rusqlite::Result<FeedbackExtraction> {
    let usage_prompt: Option<i64> = row.get(10)?;
    let usage_completion: Option<i64> = row.get(11)?;
    let usage_total: Option<i64> = row.get(12)?;
    Ok(FeedbackExtraction {
        feedback_extraction_id: row.get(0)?,
        interaction_id: row.get(1)?,
        run_id: row.get(2)?,
        feedback_action: row.get(3)?,
        model: row.get(4)?,
        prompt_template_id: row.get(5)?,
        prompt_template_sha256: row.get(6)?,
        prompt_schema_version: row.get(7)?,
        input_sha256: row.get(8)?,
        output_sha256: row.get(9)?,
        usage: usage_prompt.zip(usage_completion).zip(usage_total).map(
            |((prompt_tokens, completion_tokens), total_tokens)| crate::extraction::ModelUsage {
                prompt_tokens: prompt_tokens.max(0) as u32,
                completion_tokens: completion_tokens.max(0) as u32,
                total_tokens: total_tokens.max(0) as u32,
            },
        ),
        attempt_count: row.get::<_, i64>(13)?.max(0) as u32,
        state: row.get(14)?,
        error: row.get(15)?,
        candidate_id: row.get(16)?,
        proposal_id: row.get(17)?,
        scope_warning: row.get(18)?,
        prompt_path: row.get(19)?,
        response_path: row.get(20)?,
        normalized_output_json: row.get(21)?,
        started_at: row.get(22)?,
        completed_at: row.get(23)?,
    })
}

fn map_raw(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawRecord> {
    let origin_json: String = row.get(2)?;
    Ok(RawRecord {
        raw_id: row.get(0)?,
        original_filename: row.get(1)?,
        origin: serde_json::from_str(&origin_json).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                2,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        content_sha256: row.get(3)?,
        size_bytes: row.get(4)?,
        captured_at: row.get(5)?,
        lifecycle: row.get(6)?,
        upload_state: row.get(7)?,
        storage_key: row.get(8)?,
        deduplication_state: "canonical".to_string(),
        manifest_committed: row.get::<_, i64>(9)? != 0,
    })
}

fn map_task(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRecord> {
    Ok(TaskRecord {
        task_key: row.get(0)?,
        related_raw_id: row.get(1)?,
        state: row.get(2)?,
        attempt_count: row.get(3)?,
        last_error: row.get(4)?,
        updated_at: row.get(5)?,
    })
}

#[derive(Debug, Serialize)]
pub struct RuntimeStatus {
    pub schema_version: i32,
    pub daemon_id: String,
    pub runtime_home: String,
    pub index_ready: bool,
}

pub struct DaemonLock {
    _file: File,
}

impl DaemonLock {
    pub fn acquire(runtime_home: &Path) -> Result<Self, ConfigError> {
        std::fs::create_dir_all(runtime_home).map_err(other_error)?;
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(runtime_home.join(LOCK_FILE))
            .map_err(other_error)?;
        file.try_lock_exclusive()
            .map_err(|_| ConfigError::Invalid("daemon lock is already held".into()))?;
        Ok(Self { _file: file })
    }
}

fn lock_error() -> ConfigError {
    ConfigError::Invalid("runtime index lock is unavailable".into())
}

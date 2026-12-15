use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use fs2::FileExt;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::repo::{ConfigError, other_error};

const DATABASE_FILE: &str = "index.sqlite3";
const LOCK_FILE: &str = "daemon.lock";
pub const RUNTIME_SCHEMA_VERSION: i32 = 6;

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

#[derive(Clone)]
pub struct RuntimeStore {
    pub(crate) runtime_home: PathBuf,
    pub(crate) connection: Arc<Mutex<Connection>>,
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
                    PRAGMA user_version = 6;
                    "#,
                    source_and_extraction_schema = SOURCE_AND_EXTRACTION_SCHEMA_SQL,
                    promotion_schema = PROMOTION_SCHEMA_SQL,
                    search_schema = SEARCH_SCHEMA_SQL,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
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
                    PRAGMA user_version = 6;
                    "#,
                    source_and_extraction_schema = SOURCE_AND_EXTRACTION_SCHEMA_SQL,
                    promotion_schema = PROMOTION_SCHEMA_SQL,
                    search_schema = SEARCH_SCHEMA_SQL,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 3 {
            connection
                .execute_batch(&format!(
                    r#"
                    {promotion_schema}
                    {search_schema}
                    {relationship_schema}
                    PRAGMA user_version = 6;
                    "#,
                    promotion_schema = PROMOTION_SCHEMA_SQL,
                    search_schema = SEARCH_SCHEMA_SQL,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 4 {
            connection
                .execute_batch(&format!(
                    r#"
                    ALTER TABLE sources ADD COLUMN sensitivity TEXT NOT NULL DEFAULT 'local-only';
                    {search_schema}
                    {relationship_schema}
                    PRAGMA user_version = 6;
                    "#,
                    search_schema = SEARCH_SCHEMA_SQL,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                ))
                .map_err(other_error)?;
        } else if found == 5 {
            connection
                .execute_batch(&format!(
                    r#"
                    {relationship_schema}
                    PRAGMA user_version = 6;
                    "#,
                    relationship_schema = RELATIONSHIP_SCHEMA_SQL,
                ))
                .map_err(other_error)?;
        } else if found != RUNTIME_SCHEMA_VERSION {
            return Err(ConfigError::Other(anyhow::anyhow!(
                "runtime schema version {found} is incompatible; migrate or rebuild the runtime index"
            )));
        }

        Ok(Self {
            runtime_home: runtime_home.to_path_buf(),
            connection: Arc::new(Mutex::new(connection)),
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
}

impl RuntimeStore {
    pub fn reset_projections(&self) -> Result<(), ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .execute_batch(
                "DELETE FROM proposals; DELETE FROM assertions; DELETE FROM objects; DELETE FROM search_documents; DELETE FROM search_fts; DELETE FROM candidates; DELETE FROM extraction_records; DELETE FROM sources; DELETE FROM chunks; DELETE FROM chunk_sets; DELETE FROM ingestion_tasks; DELETE FROM raws;",
            )
            .map_err(other_error)?;
        Ok(())
    }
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

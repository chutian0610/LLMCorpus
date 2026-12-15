use std::{
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use fs2::FileExt;
use rusqlite::Connection;
use serde::Serialize;

use crate::repo::{ConfigError, other_error};

const DATABASE_FILE: &str = "index.sqlite3";
const LOCK_FILE: &str = "daemon.lock";

#[derive(Clone)]
pub struct RuntimeStore {
    runtime_home: PathBuf,
    connection: Arc<Mutex<Connection>>,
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
                .execute_batch(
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
                    PRAGMA user_version = 1;
                    "#,
                )
                .map_err(other_error)?;
        } else if found != crate::config::APPLICATION_SCHEMA_VERSION {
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
            index_ready,
        })
    }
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

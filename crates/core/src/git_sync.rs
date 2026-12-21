use std::{
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, LazyLock, Mutex},
};

use chrono::{DateTime, Utc};

use crate::{
    config::Config,
    repo::ConfigError,
    runtime::{GitSyncStatus, RuntimeStore},
};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("git sync command failed: {0}")]
    Command(String),
    #[error("another git sync operation is already running")]
    Busy,
}

#[derive(Clone)]
pub struct GitSyncService {
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
    operation_lock: Arc<Mutex<()>>,
}

static SHARED_OPERATION_LOCK: LazyLock<Arc<Mutex<()>>> = LazyLock::new(|| Arc::new(Mutex::new(())));

pub fn shared_operation_lock() -> Arc<Mutex<()>> {
    SHARED_OPERATION_LOCK.clone()
}

struct SyncObservation {
    state: &'static str,
    local_head: Option<String>,
    remote_head: Option<String>,
    ahead_count: u64,
    behind_count: u64,
    divergent_paths: Vec<String>,
    backup_branch: Option<String>,
    error: Option<String>,
}

impl GitSyncService {
    pub fn new(
        repository: impl Into<PathBuf>,
        config: Config,
        store: RuntimeStore,
        operation_lock: Arc<Mutex<()>>,
    ) -> Self {
        Self {
            repository: repository.into(),
            config,
            store,
            operation_lock,
        }
    }

    pub fn run_once(&self) -> Result<GitSyncStatus, SyncError> {
        let _single_flight = self
            .operation_lock
            .try_lock()
            .map_err(|_| SyncError::Busy)?;
        let observation = if !self.config.git_sync.enabled {
            self.disabled()
        } else {
            match self.observe() {
                Ok(observation) => observation,
                Err(error) => self.failure(&error.to_string()),
            }
        };
        Ok(self.save(observation)?)
    }

    fn disabled(&self) -> SyncObservation {
        SyncObservation {
            state: "disabled",
            local_head: None,
            remote_head: None,
            ahead_count: 0,
            behind_count: 0,
            divergent_paths: Vec::new(),
            backup_branch: None,
            error: None,
        }
    }

    fn observe(&self) -> Result<SyncObservation, SyncError> {
        let dirty_bytes = self.git(&["status", "--porcelain", "--untracked-files=no"])?;
        let dirty = String::from_utf8_lossy(&dirty_bytes);
        if !dirty.trim().is_empty() {
            return Ok(SyncObservation {
                state: "dirty_worktree",
                ..self.empty_observation()
            });
        }
        let local_head = self.git_value(&["rev-parse", "HEAD"])?;
        let branch = self.git_value(&["branch", "--show-current"])?;
        if branch.trim().is_empty() {
            return Ok(SyncObservation {
                state: "detached_head",
                local_head: Some(local_head),
                ..self.empty_observation()
            });
        }

        let remote_ref = format!("{}/{}", self.config.git_sync.remote, branch);
        self.git(&["fetch", "--prune", &self.config.git_sync.remote])?;
        let remote_head = self.git_value(&["rev-parse", &remote_ref])?;
        let counts = self.git_value(&[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{local_head}...{remote_head}"),
        ])?;
        let mut counts = counts.split_whitespace();
        let ahead_count = parse_count(counts.next());
        let behind_count = parse_count(counts.next());

        if ahead_count == 0 && behind_count > 0 {
            self.git(&["merge", "--ff-only", &remote_ref])?;
            let local_head = self.git_value(&["rev-parse", "HEAD"])?;
            Ok(SyncObservation {
                state: "fast_forwarded",
                local_head: Some(local_head),
                remote_head: Some(remote_head),
                ahead_count: 0,
                behind_count,
                ..self.empty_observation()
            })
        } else if behind_count == 0 && ahead_count > 0 {
            Ok(SyncObservation {
                state: "local_ahead",
                local_head: Some(local_head),
                remote_head: Some(remote_head),
                ahead_count,
                behind_count: 0,
                ..self.empty_observation()
            })
        } else {
            let backup_branch = format!("llmcorpus/divergence/{local_head}");
            let existing = Command::new("git")
                .current_dir(&self.repository)
                .args([
                    "branch",
                    "--list",
                    "--format=%(refname:short)",
                    &backup_branch,
                ])
                .output()
                .map_err(|error| SyncError::Command(error.to_string()))?;
            if !existing.status.success()
                || String::from_utf8_lossy(&existing.stdout).trim().is_empty()
            {
                self.git(&["branch", &backup_branch, &local_head])?;
            }
            let merge_base = self.git_value(&["merge-base", &local_head, &remote_head])?;
            let divergent_paths = String::from_utf8_lossy(&self.git(&[
                "diff",
                "--name-only",
                &format!("{merge_base}..{remote_head}"),
            ])?)
            .lines()
            .take(50)
            .map(str::to_string)
            .collect();
            Ok(SyncObservation {
                state: "diverged",
                local_head: Some(local_head),
                remote_head: Some(remote_head),
                ahead_count,
                behind_count,
                divergent_paths,
                backup_branch: Some(backup_branch),
                error: None,
            })
        }
    }

    fn empty_observation(&self) -> SyncObservation {
        SyncObservation {
            state: "",
            local_head: None,
            remote_head: None,
            ahead_count: 0,
            behind_count: 0,
            divergent_paths: Vec::new(),
            backup_branch: None,
            error: None,
        }
    }

    fn failure(&self, error: &str) -> SyncObservation {
        let previous = self.store.git_sync_status().ok().flatten();
        let previous_attempt_count = previous.as_ref().map_or(0, |status| status.attempt_count);
        let attempt_count = previous_attempt_count.saturating_add(1);
        let dead_letter = attempt_count >= u64::from(self.config.tasks.max_attempts);
        let state = if dead_letter { "dead_letter" } else { "error" };
        SyncObservation {
            state,
            local_head: previous
                .as_ref()
                .and_then(|status| status.local_head.clone()),
            remote_head: previous
                .as_ref()
                .and_then(|status| status.remote_head.clone()),
            ahead_count: previous.as_ref().map_or(0, |status| status.ahead_count),
            behind_count: previous.as_ref().map_or(0, |status| status.behind_count),
            divergent_paths: previous
                .as_ref()
                .map(|status| status.divergent_paths.clone())
                .unwrap_or_default(),
            backup_branch: previous
                .as_ref()
                .and_then(|status| status.backup_branch.clone()),
            error: Some(error.to_string()),
        }
    }

    fn retry_at(&self, attempt_count: u64) -> String {
        let exponent = attempt_count.saturating_sub(1);
        let backoff_seconds = self
            .config
            .tasks
            .backoff_base_seconds
            .saturating_pow(u32::try_from(exponent).unwrap_or(u32::MAX))
            .min(self.config.tasks.backoff_max_seconds);
        (Utc::now() + chrono::Duration::seconds(i64::try_from(backoff_seconds).unwrap_or(i64::MAX)))
            .to_rfc3339()
    }

    fn save(&self, observation: SyncObservation) -> Result<GitSyncStatus, ConfigError> {
        let previous = self.store.git_sync_status()?;
        let retrying = observation.error.is_some();
        let attempt_count = if retrying {
            previous.as_ref().map_or(0, |status| status.attempt_count) + 1
        } else {
            0
        };
        let next_retry_at = if observation.state == "error" {
            Some(self.retry_at(attempt_count))
        } else {
            None
        };
        let status = GitSyncStatus {
            enabled: self.config.git_sync.enabled,
            state: observation.state.to_string(),
            local_head: observation.local_head,
            remote_head: observation.remote_head,
            ahead_count: observation.ahead_count,
            behind_count: observation.behind_count,
            divergent_paths: observation.divergent_paths,
            backup_branch: observation.backup_branch,
            last_checked_at: Some(Utc::now().to_rfc3339()),
            last_error: observation.error,
            attempt_count,
            next_retry_at,
        };
        self.store.save_git_sync_status(&status)?;
        Ok(status)
    }

    fn git(&self, arguments: &[&str]) -> Result<Vec<u8>, SyncError> {
        let output = Command::new("git")
            .current_dir(&self.repository)
            .args(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|error| SyncError::Command(error.to_string()))?;
        if !output.status.success() {
            return Err(SyncError::Command(
                String::from_utf8_lossy(&output.stderr).trim().to_string(),
            ));
        }
        Ok(output.stdout)
    }

    fn git_value(&self, arguments: &[&str]) -> Result<String, SyncError> {
        Ok(String::from_utf8_lossy(&self.git(arguments)?)
            .trim()
            .to_string())
    }
}

fn parse_count(value: Option<&str>) -> u64 {
    value.and_then(|value| value.parse().ok()).unwrap_or(0)
}

pub fn retry_due(status: &GitSyncStatus) -> bool {
    status
        .next_retry_at
        .as_deref()
        .and_then(|timestamp| DateTime::parse_from_rfc3339(timestamp).ok())
        .is_none_or(|retry_at| Utc::now() >= retry_at.with_timezone(&Utc))
}

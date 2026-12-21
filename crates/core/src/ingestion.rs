use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    chunks::{CHUNKING_ALGORITHM, ChunkSetManifest},
    config::Config,
    ids::StableId,
    repo::ConfigError,
    runtime::{RawOrigin, RawRecord, RuntimeStore, TaskRecord},
    storage::RawBlobStorage,
};

#[derive(Debug, Default, Serialize)]
pub struct RawIngestionReport {
    pub captured: Vec<RawRecord>,
    pub resumed: Vec<RawRecord>,
    pub deduplicated: Vec<RawRecord>,
    pub invalid: Vec<String>,
    pub unstable: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct RebuildIndexReport {
    pub raw_count: usize,
    pub chunk_set_count: usize,
    pub chunk_count: usize,
    pub task_count: usize,
}

pub struct RawIngestionService {
    repository: PathBuf,
    config: Config,
    store: RuntimeStore,
    storage: Arc<dyn RawBlobStorage>,
    scan_lock: Arc<tokio::sync::Mutex<()>>,
}

impl RawIngestionService {
    pub fn new(
        repository: impl Into<PathBuf>,
        config: Config,
        store: RuntimeStore,
        storage: Arc<dyn RawBlobStorage>,
    ) -> Self {
        Self {
            repository: repository.into(),
            config,
            store,
            storage,
            scan_lock: Arc::new(tokio::sync::Mutex::new(())),
        }
    }

    pub async fn run_once(&self) -> Result<RawIngestionReport, ConfigError> {
        let _scan_guard = self.scan_lock.lock().await;
        let mut report = RawIngestionReport::default();
        self.reconcile_manifests().await?;
        let inbox = self.repository.join("raw-inbox");
        let mut entries = tokio::fs::read_dir(&inbox)
            .await
            .map_err(crate::repo::other_error)?;
        let mut paths = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(crate::repo::other_error)?
        {
            let path = entry.path();
            if path.extension().is_some_and(|extension| extension == "md") {
                paths.push(path);
            }
        }
        paths.sort();

        for path in paths {
            self.process_path(&path, &mut report).await?;
        }
        Ok(report)
    }

    async fn reconcile_manifests(&self) -> Result<(), ConfigError> {
        let manifest_dir = self.repository.join("raw");
        let mut entries = tokio::fs::read_dir(&manifest_dir)
            .await
            .map_err(crate::repo::other_error)?;
        let mut paths = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(crate::repo::other_error)?
        {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "yaml")
            {
                paths.push(path);
            }
        }
        paths.sort();

        for path in paths {
            let yaml = tokio::fs::read_to_string(&path)
                .await
                .map_err(crate::repo::other_error)?;
            let manifest = parse_raw_manifest(&yaml)?;
            if let Some(existing) = self.store.find_raw_by_hash(&manifest.content_sha256)?
                && existing.raw_id != manifest.raw_id
            {
                return Err(crate::repo::other_error(format!(
                    "Raw manifest {} conflicts with existing content hash owned by {}",
                    manifest.raw_id, existing.raw_id
                )));
            }
            let raw_record = RawRecord {
                raw_id: manifest.raw_id.clone(),
                original_filename: manifest.original_filename.clone(),
                origin: manifest.origin.clone(),
                content_sha256: manifest.content_sha256.clone(),
                size_bytes: manifest.size_bytes,
                captured_at: manifest.captured_at.clone(),
                lifecycle: manifest.lifecycle.status.clone(),
                upload_state: manifest.storage.upload_state.clone(),
                storage_key: manifest.storage.key.clone(),
                deduplication_state: "canonical".to_string(),
                manifest_committed: true,
            };
            self.store.upsert_authoritative_raw(&raw_record)?;
            let task_key = format!("original_raw:{}", manifest.raw_id);
            self.store.upsert_task(&task_key, &manifest.raw_id)?;
            self.store
                .record_task_result(&task_key, &manifest.raw_id, "completed", None)?;
            self.ensure_chunk_set(&raw_record, None).await?;
        }
        Ok(())
    }

    async fn process_path(
        &self,
        path: &Path,
        report: &mut RawIngestionReport,
    ) -> Result<(), ConfigError> {
        let first_hash = hash_path(path).await?;
        let interval = self.config.tasks.stability_interval_seconds;
        tokio::time::sleep(Duration::from_secs(interval)).await;
        let second_hash = hash_path(path).await?;
        let content = tokio::fs::read(path)
            .await
            .map_err(crate::repo::other_error)?;
        let final_hash = hash_bytes(&content);
        if first_hash != second_hash || second_hash != final_hash {
            report.unstable.push(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            );
            return Ok(());
        }
        if std::str::from_utf8(&content).is_err() {
            report.invalid.push(
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            );
            return Ok(());
        }
        let content_sha256 = first_hash;
        let size_bytes = content.len() as u64;
        let original_filename = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let relative_path = path
            .strip_prefix(&self.repository)
            .map_err(crate::repo::other_error)?
            .to_string_lossy()
            .into_owned();
        let origin = RawOrigin {
            kind: "obsidian_clip".to_string(),
            local_relative_path: Some(relative_path),
        };

        let existing = self.store.find_raw_by_hash(&content_sha256)?;
        let existed = existing.is_some();
        let raw;
        if let Some(existing) = existing {
            raw = existing;
            if raw.manifest_committed {
                let task_key = format!("original_raw:{}", raw.raw_id);
                let task = self.store.upsert_task(&task_key, &raw.raw_id)?;
                if task.state == "completed" {
                    let mut deduplicated = raw.clone();
                    deduplicated.deduplication_state = "deduplicated".to_string();
                    self.ensure_chunk_set(&raw, None).await?;
                    report.deduplicated.push(deduplicated);
                    return Ok(());
                }
                self.store
                    .record_task_result(&task.task_key, &raw.raw_id, "completed", None)?;
                return Ok(());
            }
        } else {
            let raw_id = StableId::generate("raw_")?.as_str().to_string();
            let storage_key = format!("raw/{content_sha256}");
            let captured_at = Utc::now().to_rfc3339();
            raw = RawRecord {
                raw_id,
                original_filename,
                origin: origin.clone(),
                content_sha256,
                size_bytes,
                captured_at,
                lifecycle: "active".to_string(),
                upload_state: "captured".to_string(),
                storage_key,
                deduplication_state: "canonical".to_string(),
                manifest_committed: false,
            };
            self.store.upsert_authoritative_raw(&raw)?;
        }
        let task_key = format!("original_raw:{}", raw.raw_id);

        let task = self.store.upsert_task(&task_key, &raw.raw_id)?;
        if task.state == "dead_letter" {
            return Ok(());
        }
        if task.state == "retrying" && !retry_due(&task, &self.config) {
            return Ok(());
        }

        let cache_path = self
            .runtime_home()
            .join("raw-blobs")
            .join(raw.storage_key.replace('/', "_"));
        if let Some(parent) = cache_path.parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(crate::repo::other_error)?;
        }
        tokio::fs::write(&cache_path, &content)
            .await
            .map_err(crate::repo::other_error)?;

        self.store.begin_task_attempt(&task.task_key, "uploading")?;
        let storage = self.storage.clone();
        let storage_key = raw.storage_key.clone();
        let content_sha256 = raw.content_sha256.clone();
        let upload_content = content.clone();
        let upload_result = tokio::task::spawn_blocking(move || {
            storage.put_original(&storage_key, &content_sha256, &upload_content)
        })
        .await
        .map_err(|error| crate::repo::other_error(error.to_string()))?;
        if let Err(error) = upload_result {
            let attempts = task.attempt_count + 1;
            let error_message = error.to_string();
            let state = if attempts >= self.config.tasks.max_attempts {
                "dead_letter"
            } else {
                "retrying"
            };
            self.store.record_task_result(
                &task.task_key,
                &raw.raw_id,
                state,
                Some(&error_message),
            )?;
            return Ok(());
        }

        let manifest = RawManifest {
            api_version: 1,
            raw_id: raw.raw_id.clone(),
            kind: "original".to_string(),
            media_type: "text/markdown".to_string(),
            original_filename: raw.original_filename.clone(),
            origin: raw.origin.clone(),
            content_sha256: raw.content_sha256.clone(),
            size_bytes: raw.size_bytes,
            captured_at: raw.captured_at.clone(),
            lifecycle: RawManifestLifecycle {
                status: "active".to_string(),
                archived_at: None,
                restore_requests: BTreeMap::new(),
            },
            storage: RawManifestStorage {
                backend: "webdav".to_string(),
                key: raw.storage_key.clone(),
                upload_state: "uploaded".to_string(),
            },
            deduplication: RawManifestDeduplication {
                canonical_sha256: raw.content_sha256.clone(),
                duplicate_of_raw_id: None,
            },
            source_id: None,
        };
        let manifest_path = self.repository.join(format!("raw/{}.yaml", raw.raw_id));
        let yaml = serde_yaml::to_string(&manifest).map_err(crate::repo::other_error)?;
        tokio::fs::write(&manifest_path, yaml)
            .await
            .map_err(crate::repo::other_error)?;
        commit_raw_manifest(&self.repository, &manifest_path, &self.config)?;

        let mut completed = raw.clone();
        completed.upload_state = "uploaded".to_string();
        completed.manifest_committed = true;
        self.ensure_chunk_set(&raw, Some(&content)).await?;
        self.store.mark_manifest_committed(&raw.raw_id)?;
        self.store
            .record_task_result(&task.task_key, &raw.raw_id, "completed", None)?;
        if existed {
            report.resumed.push(completed);
        } else {
            report.captured.push(completed);
        }
        Ok(())
    }

    fn runtime_home(&self) -> PathBuf {
        self.config.runtime.home.clone()
    }

    async fn ensure_chunk_set(
        &self,
        raw: &RawRecord,
        content: Option<&[u8]>,
    ) -> Result<(), ConfigError> {
        let raw_manifest_dir = self.repository.join("chunks").join(&raw.raw_id);
        tokio::fs::create_dir_all(&raw_manifest_dir)
            .await
            .map_err(crate::repo::other_error)?;
        let mut entries = tokio::fs::read_dir(&raw_manifest_dir)
            .await
            .map_err(crate::repo::other_error)?;
        let mut manifest_paths = Vec::new();
        while let Some(entry) = entries
            .next_entry()
            .await
            .map_err(crate::repo::other_error)?
        {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "yaml")
            {
                manifest_paths.push(path);
            }
        }
        manifest_paths.sort();
        for path in manifest_paths {
            let yaml = tokio::fs::read_to_string(&path)
                .await
                .map_err(crate::repo::other_error)?;
            let manifest: ChunkSetManifest =
                serde_yaml::from_str(&yaml).map_err(crate::repo::other_error)?;
            manifest.validate()?;
            if manifest.original_raw_id != raw.raw_id
                || manifest.readable_raw_id != raw.raw_id
                || manifest.source_sha256 != raw.content_sha256
            {
                return Err(crate::repo::other_error(format!(
                    "Chunk manifest {} has invalid Raw lineage",
                    path.display()
                )));
            }
            if manifest.algorithm == CHUNKING_ALGORITHM
                && manifest.source_sha256 == raw.content_sha256
            {
                self.store.save_chunk_set(&manifest)?;
                commit_authoritative_file(
                    &self.repository,
                    &path,
                    &self.config,
                    &format!("chore(chunks): commit {}", manifest.chunk_set_id),
                )?;
                return Ok(());
            }
        }

        let content = match content {
            Some(content) => content.to_vec(),
            None => {
                let cache_path = raw_cache_path(&self.config.runtime.home, &raw.storage_key);
                tokio::fs::read(&cache_path)
                    .await
                    .map_err(crate::repo::other_error)?
            }
        };
        let source = std::str::from_utf8(&content)
            .map_err(|_| crate::repo::other_error("Raw artifact is not UTF-8 Markdown"))?;
        let chunk_set_id = StableId::generate("chunkset_")?;
        let manifest = ChunkSetManifest::new(
            &raw.raw_id,
            &raw.raw_id,
            &chunk_set_id,
            source,
            Utc::now().to_rfc3339(),
        )?;
        let manifest_path = raw_manifest_dir.join(format!("{}.yaml", manifest.chunk_set_id));
        let yaml = serde_yaml::to_string(&manifest).map_err(crate::repo::other_error)?;
        tokio::fs::write(&manifest_path, yaml)
            .await
            .map_err(crate::repo::other_error)?;
        self.store.save_chunk_set(&manifest)?;
        commit_authoritative_file(
            &self.repository,
            &manifest_path,
            &self.config,
            &format!("chore(chunks): commit {}", manifest.chunk_set_id),
        )
    }

    pub async fn rebuild_index(&self) -> Result<RebuildIndexReport, ConfigError> {
        self.store.reset_projections()?;
        self.reconcile_manifests().await?;
        Ok(RebuildIndexReport {
            raw_count: self.store.list_raws()?.len(),
            chunk_set_count: self.store.list_chunk_sets()?.len(),
            chunk_count: self.store.list_chunks()?.len(),
            task_count: self.store.list_tasks()?.len(),
        })
    }

    pub fn storage(&self) -> Arc<dyn RawBlobStorage> {
        self.storage.clone()
    }
}

pub const RAW_LIFECYCLE_STATUSES: [&str; 3] = ["active", "pinned", "archived"];
pub const RAW_RESTORE_TARGETS: [&str; 2] = ["active", "pinned"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawManifest {
    pub api_version: u32,
    pub raw_id: String,
    pub kind: String,
    pub media_type: String,
    pub original_filename: String,
    pub origin: RawOrigin,
    pub content_sha256: String,
    pub size_bytes: u64,
    pub captured_at: String,
    pub lifecycle: RawManifestLifecycle,
    pub storage: RawManifestStorage,
    pub deduplication: RawManifestDeduplication,
    pub source_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawManifestLifecycle {
    pub status: String,
    pub archived_at: Option<String>,
    #[serde(default)]
    pub restore_requests: BTreeMap<String, RawRestoreRequest>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawRestoreRequest {
    pub target_status: String,
    pub requested_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawManifestStorage {
    pub backend: String,
    pub key: String,
    pub upload_state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawManifestDeduplication {
    pub canonical_sha256: String,
    pub duplicate_of_raw_id: Option<String>,
}

pub fn parse_raw_manifest(content: &str) -> Result<RawManifest, ConfigError> {
    let manifest: RawManifest = serde_yaml::from_str(content).map_err(crate::repo::other_error)?;
    StableId::parse(&manifest.raw_id, "raw_")?;
    DateTime::parse_from_rfc3339(&manifest.captured_at)
        .map_err(|_| crate::repo::other_error("Raw captured_at must be an RFC 3339 timestamp"))?;
    if !RAW_LIFECYCLE_STATUSES.contains(&manifest.lifecycle.status.as_str()) {
        return Err(crate::repo::other_error(format!(
            "Raw lifecycle status {} is outside the controlled vocabulary",
            manifest.lifecycle.status
        )));
    }
    if manifest.lifecycle.status == "archived" {
        let archived_at = manifest.lifecycle.archived_at.as_deref().ok_or_else(|| {
            crate::repo::other_error("archived Raw manifest requires archived_at")
        })?;
        DateTime::parse_from_rfc3339(archived_at)
            .map_err(|_| crate::repo::other_error("Raw archived_at must be RFC 3339"))?;
    } else if manifest.lifecycle.archived_at.is_some() {
        return Err(crate::repo::other_error(
            "only an archived Raw manifest may set archived_at",
        ));
    } else if !manifest.lifecycle.restore_requests.is_empty() {
        return Err(crate::repo::other_error(
            "only an archived Raw manifest may contain restore requests",
        ));
    }
    for (device_id, request) in &manifest.lifecycle.restore_requests {
        crate::device::validate_device_identity(device_id)?;
        if !RAW_RESTORE_TARGETS.contains(&request.target_status.as_str()) {
            return Err(crate::repo::other_error(format!(
                "Raw restore target {} is outside the controlled vocabulary",
                request.target_status
            )));
        }
        DateTime::parse_from_rfc3339(&request.requested_at).map_err(|_| {
            crate::repo::other_error("restore requested_at must be an RFC 3339 timestamp")
        })?;
    }
    Ok(manifest)
}

pub fn render_raw_manifest(manifest: &RawManifest) -> Result<String, ConfigError> {
    let mut rendered = manifest.clone();
    if rendered.lifecycle.status != "archived" {
        rendered.lifecycle.restore_requests.clear();
    }
    serde_yaml::to_string(&rendered).map_err(crate::repo::other_error)
}

pub(crate) fn retry_due(task: &TaskRecord, config: &Config) -> bool {
    let Ok(updated_at) = DateTime::parse_from_rfc3339(&task.updated_at) else {
        return true;
    };
    let exponent = task.attempt_count;
    let exponential_backoff = config.tasks.backoff_base_seconds.saturating_pow(exponent);
    let backoff_seconds = exponential_backoff.min(config.tasks.backoff_max_seconds);
    let next_attempt_at = updated_at.with_timezone(&Utc)
        + chrono::Duration::seconds(i64::try_from(backoff_seconds).unwrap_or(i64::MAX));
    Utc::now() >= next_attempt_at
}

pub async fn hash_path(path: &Path) -> Result<String, ConfigError> {
    let content = tokio::fs::read(path)
        .await
        .map_err(crate::repo::other_error)?;
    Ok(hash_bytes(&content))
}

pub fn hash_bytes(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    format!("{:x}", hasher.finalize())
}

pub(crate) fn commit_raw_manifest(
    repository: &Path,
    manifest_path: &Path,
    config: &Config,
) -> Result<(), ConfigError> {
    let relative = manifest_path
        .strip_prefix(repository)
        .map_err(crate::repo::other_error)?;
    run_git(repository, ["add", &relative.to_string_lossy()])?;
    let status = run_git(
        repository,
        ["status", "--porcelain", "--", &relative.to_string_lossy()],
    )?;
    if String::from_utf8_lossy(&status.stdout).trim().is_empty() {
        return Ok(());
    }
    let raw_id = manifest_path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy();
    commit_authoritative_file(
        repository,
        manifest_path,
        config,
        &format!("chore(raw): capture {raw_id}"),
    )
}

pub(crate) fn commit_authoritative_file(
    repository: &Path,
    file_path: &Path,
    config: &Config,
    message: &str,
) -> Result<(), ConfigError> {
    let relative = file_path
        .strip_prefix(repository)
        .map_err(crate::repo::other_error)?;
    run_git(repository, ["add", &relative.to_string_lossy()])?;
    let status = run_git(
        repository,
        ["status", "--porcelain", "--", &relative.to_string_lossy()],
    )?;
    if String::from_utf8_lossy(&status.stdout).trim().is_empty() {
        return Ok(());
    }
    run_git(
        repository,
        [
            "-c",
            &format!("user.name={}", config.git_sync.author_name),
            "-c",
            &format!("user.email={}", config.git_sync.author_email),
            "commit",
            "-m",
            message,
        ],
    )?;
    Ok(())
}

fn raw_cache_path(runtime_home: &Path, storage_key: &str) -> PathBuf {
    runtime_home
        .join("raw-blobs")
        .join(storage_key.replace('/', "_"))
}

fn run_git<const ARGUMENT_COUNT: usize>(
    repository: &Path,
    arguments: [&str; ARGUMENT_COUNT],
) -> Result<std::process::Output, ConfigError> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .output()
        .map_err(crate::repo::other_error)?;
    if !output.status.success() {
        return Err(crate::repo::other_error(format!(
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output)
}

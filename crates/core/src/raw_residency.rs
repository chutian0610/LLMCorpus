use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use chrono::Utc;
use sha2::{Digest, Sha256};

use crate::{
    config::Config,
    ingestion::{
        RawManifest, RawManifestLifecycle, RawRestoreRequest, commit_raw_manifest,
        parse_raw_manifest, render_raw_manifest,
    },
    repo::ConfigError,
    runtime::{RawRecord, RawResidencyRecord, RuntimeStore},
    storage::{RawBlobStorage, StorageError},
};

#[derive(Debug, thiserror::Error)]
pub enum ResidencyError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("raw {raw_id} does not exist")]
    RawNotFound { raw_id: String },
    #[error("raw lifecycle transition is invalid: {message}")]
    Invalid { message: String },
    #[error("raw lifecycle transition is a no-op")]
    Noop,
    #[error("raw manifest is uncommitted or conflicts with the authority store")]
    ManifestConflict,
    #[error("another raw lifecycle operation is already running")]
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawTargetStatus {
    Active,
    Pinned,
    Archived,
}

impl RawTargetStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Pinned => "pinned",
            Self::Archived => "archived",
        }
    }

    pub fn parse(value: &str) -> Result<Option<Self>, ResidencyError> {
        match value {
            "active" => Ok(Some(Self::Active)),
            "pinned" => Ok(Some(Self::Pinned)),
            "archived" => Ok(Some(Self::Archived)),
            "" => Ok(None),
            _ => Err(ResidencyError::Invalid {
                message: value.to_string(),
            }),
        }
    }
}

#[derive(Clone)]
pub struct RawResidencyService {
    repository: PathBuf,
    runtime_home: PathBuf,
    config: Config,
    store: RuntimeStore,
    storage: Arc<dyn RawBlobStorage>,
    operation_lock: Arc<Mutex<()>>,
}

impl RawResidencyService {
    pub fn new(
        repository: impl Into<PathBuf>,
        config: Config,
        store: RuntimeStore,
        storage: Arc<dyn RawBlobStorage>,
        operation_lock: Arc<Mutex<()>>,
    ) -> Self {
        Self {
            repository: repository.into(),
            runtime_home: config.runtime.home.clone(),
            config,
            store,
            storage,
            operation_lock,
        }
    }

    pub fn set_lifecycle(
        &self,
        raw_id: &str,
        target: RawTargetStatus,
    ) -> Result<RawResidencyRecord, ResidencyError> {
        let _authority = self.acquire()?;
        let raw = self.raw(raw_id)?;
        let mut manifest = self.load_manifest(&raw)?;
        let current = target_status(&manifest.lifecycle.status)?;
        if current == target {
            return Err(ResidencyError::Noop);
        }
        if current == RawTargetStatus::Archived {
            return Err(ResidencyError::Invalid {
                message: "use request_restore to leave archived".to_string(),
            });
        }

        if target == RawTargetStatus::Archived {
            if self.storage.head_original(&raw.storage_key)?.is_none() {
                return Err(StorageError::ObjectNotFound.into());
            }
            manifest.lifecycle.status = target.as_str().to_string();
            manifest.lifecycle.archived_at = Some(Utc::now().to_rfc3339());
            manifest.lifecycle.restore_requests.clear();
            self.commit(raw_id, &manifest)?;
            self.delete_local_cache(&raw)?;
        } else {
            manifest.lifecycle.status = target.as_str().to_string();
            manifest.lifecycle.archived_at = None;
            manifest.lifecycle.restore_requests.clear();
            self.commit(raw_id, &manifest)?;
        }

        self.project(
            raw_id,
            target.as_str(),
            Some(target != RawTargetStatus::Archived),
            None,
        )
    }

    pub fn request_restore(
        &self,
        raw_id: &str,
        target: RawTargetStatus,
    ) -> Result<RawResidencyRecord, ResidencyError> {
        let _authority = self.acquire()?;
        if target == RawTargetStatus::Archived {
            return Err(ResidencyError::Invalid {
                message: "restore target must be active or pinned".to_string(),
            });
        }
        let raw = self.raw(raw_id)?;
        let mut manifest = self.load_manifest(&raw)?;
        let current = target_status(&manifest.lifecycle.status)?;
        if current != RawTargetStatus::Archived {
            return Err(ResidencyError::Noop);
        }
        if self.storage.head_original(&raw.storage_key)?.is_none() {
            return Err(StorageError::ObjectNotFound.into());
        }
        let device_id = self.store.device_id()?;
        manifest.lifecycle.restore_requests.insert(
            device_id.clone(),
            RawRestoreRequest {
                target_status: target.as_str().to_string(),
                requested_at: Utc::now().to_rfc3339(),
            },
        );
        self.commit(raw_id, &manifest)?;
        self.project(raw_id, "archived", None, Some(target.as_str()))
    }

    pub fn cancel_restore(
        &self,
        raw_id: &str,
        device_id: &str,
    ) -> Result<RawResidencyRecord, ResidencyError> {
        let _authority = self.acquire()?;
        crate::device::validate_device_identity(device_id)?;
        let raw = self.raw(raw_id)?;
        let mut manifest = self.load_manifest(&raw)?;
        if !manifest
            .lifecycle
            .restore_requests
            .remove(device_id)
            .is_some()
        {
            return Err(ResidencyError::Invalid {
                message: "restore request does not exist".to_string(),
            });
        }
        self.commit(raw_id, &manifest)?;
        self.project(raw_id, "archived", None, None)
    }

    pub fn reconcile(&self) -> Result<(), ResidencyError> {
        let _authority = self.acquire()?;
        for raw in self.store.list_raws()? {
            let manifest = self.load_manifest(&raw)?;
            let status = target_status(&manifest.lifecycle.status)?;
            let device_id = self.store.device_id()?;
            let own_request = manifest.lifecycle.restore_requests.get(&device_id).cloned();
            if let Some(request) = own_request {
                let target = RawTargetStatus::parse(&request.target_status)?.ok_or_else(|| {
                    ResidencyError::Invalid {
                        message: request.target_status.clone(),
                    }
                })?;
                let content = self.download_verified(&raw)?;
                self.install_local_cache(&raw, &content)?;
                let mut restored = manifest;
                restored.lifecycle.status = target.as_str().to_string();
                restored.lifecycle.archived_at = None;
                restored.lifecycle.restore_requests.clear();
                self.commit(&raw.raw_id, &restored)?;
                self.project(&raw.raw_id, target.as_str(), Some(true), None)?;
            } else if status == RawTargetStatus::Archived {
                self.delete_local_cache(&raw)?;
                self.project(&raw.raw_id, status.as_str(), Some(false), None)?;
            } else if self.config.webdav.sync_original_raw {
                let content = self.download_verified(&raw)?;
                self.install_local_cache(&raw, &content)?;
                self.project(&raw.raw_id, status.as_str(), Some(true), None)?;
            } else {
                self.project(&raw.raw_id, status.as_str(), None, None)?;
            }
        }
        Ok(())
    }

    fn acquire(&self) -> Result<std::sync::MutexGuard<'_, ()>, ResidencyError> {
        self.operation_lock
            .try_lock()
            .map_err(|_| ResidencyError::Busy)
    }

    fn raw(&self, raw_id: &str) -> Result<RawRecord, ResidencyError> {
        self.store
            .get_raw(raw_id)?
            .ok_or_else(|| ResidencyError::RawNotFound {
                raw_id: raw_id.to_string(),
            })
    }

    fn load_manifest(&self, raw: &RawRecord) -> Result<RawManifest, ResidencyError> {
        let path = self.manifest_path(&raw.raw_id);
        if !raw.manifest_committed {
            return Err(ResidencyError::ManifestConflict);
        }
        parse_raw_manifest(&std::fs::read_to_string(path).map_err(crate::repo::other_error)?)
            .map_err(ResidencyError::from)
    }

    fn commit(&self, raw_id: &str, manifest: &RawManifest) -> Result<(), ResidencyError> {
        let path = self.manifest_path(raw_id);
        std::fs::write(&path, render_raw_manifest(manifest)?).map_err(crate::repo::other_error)?;
        commit_raw_manifest(&self.repository, &path, &self.config)?;
        Ok(())
    }

    fn manifest_path(&self, raw_id: &str) -> PathBuf {
        self.repository.join("raw").join(format!("{raw_id}.yaml"))
    }

    fn cache_path(&self, raw: &RawRecord) -> PathBuf {
        self.runtime_home
            .join("raw-blobs")
            .join(raw.storage_key.replace('/', "_"))
    }

    fn delete_local_cache(&self, raw: &RawRecord) -> Result<(), ResidencyError> {
        let path = self.cache_path(raw);
        if path.exists() {
            let content = std::fs::read(&path).map_err(crate::repo::other_error)?;
            if content_hash(&content) != raw.content_sha256 {
                return Err(StorageError::HashMismatch {
                    expected: raw.content_sha256.clone(),
                    found: content_hash(&content),
                }
                .into());
            }
            std::fs::remove_file(&path).map_err(crate::repo::other_error)?;
        }
        Ok(())
    }

    fn download_verified(&self, raw: &RawRecord) -> Result<Vec<u8>, ResidencyError> {
        let local_path = self.cache_path(raw);
        if let Ok(content) = std::fs::read(&local_path)
            && content_hash(&content) == raw.content_sha256
        {
            return Ok(content);
        }
        Ok(self
            .storage
            .get_original(&raw.storage_key, &raw.content_sha256)?)
    }

    fn install_local_cache(&self, raw: &RawRecord, content: &[u8]) -> Result<(), ResidencyError> {
        if content_hash(content) != raw.content_sha256 {
            return Err(StorageError::HashMismatch {
                expected: raw.content_sha256.clone(),
                found: content_hash(content),
            }
            .into());
        }
        let path = self.cache_path(raw);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(crate::repo::other_error)?;
        }
        let temporary = path.with_extension("tmp");
        std::fs::write(&temporary, content).map_err(crate::repo::other_error)?;
        std::fs::rename(&temporary, &path).map_err(crate::repo::other_error)?;
        Ok(())
    }

    fn project(
        &self,
        raw_id: &str,
        status: &str,
        local_resident: Option<bool>,
        restore_requested: Option<&str>,
    ) -> Result<RawResidencyRecord, ResidencyError> {
        let remote_available = if local_resident == Some(true) {
            Some(true)
        } else {
            match self.storage.head_original(&self.raw(raw_id)?.storage_key) {
                Ok(head) => Some(head.is_some()),
                Err(StorageError::ObjectNotFound) => Some(false),
                Err(_) => None,
            }
        };
        let sync_state = if restore_requested.is_some() {
            "restoring"
        } else if status == "archived" && local_resident == Some(true) {
            "archive_pending"
        } else if local_resident == Some(true) {
            "resident"
        } else if remote_available == Some(false) {
            "error"
        } else {
            "remote_only"
        };
        let now = Utc::now().to_rfc3339();
        let record = RawResidencyRecord {
            raw_id: raw_id.to_string(),
            local_resident,
            local_residency_checked_at: local_resident.map(|_| now.clone()),
            remote_available,
            remote_checked_at: Some(now.clone()),
            restore_requested: restore_requested.map(str::to_string),
            restore_requested_at: restore_requested.map(|_| now),
            device_id: self.store.device_id()?,
            sync_state: sync_state.to_string(),
            last_sync_error: None,
        };
        self.store.save_raw_residency(&record)?;
        Ok(record)
    }
}

fn target_status(status: &str) -> Result<RawTargetStatus, ResidencyError> {
    RawTargetStatus::parse(status)?.ok_or_else(|| ResidencyError::Invalid {
        message: status.to_string(),
    })
}

fn content_hash(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

pub fn restore_requests(manifest: &RawManifest) -> &BTreeMap<String, RawRestoreRequest> {
    &manifest.lifecycle.restore_requests
}

pub fn lifecycle(manifest: &RawManifestLifecycle) -> &str {
    &manifest.status
}

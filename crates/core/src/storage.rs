use std::{collections::HashMap, sync::Mutex};

use sha2::{Digest, Sha256};

#[derive(Debug)]
pub enum StorageError {
    Unavailable(String),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) => write!(formatter, "WebDAV unavailable: {message}"),
        }
    }
}

pub trait RawBlobStorage: Send + Sync {
    fn put_original(
        &self,
        key: &str,
        content_sha256: &str,
        content: &[u8],
    ) -> Result<(), StorageError>;
}

fn computed_sha256(content: &[u8]) -> String {
    format!("{:x}", Sha256::digest(content))
}

#[derive(Default)]
pub struct MemoryStorage {
    objects: Mutex<HashMap<String, Vec<u8>>>,
    original_puts: Mutex<Vec<Vec<u8>>>,
}

impl MemoryStorage {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn puts(&self, _kind: &str) -> Vec<Vec<u8>> {
        self.original_puts.lock().unwrap().clone()
    }
    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.objects.lock().unwrap().get(key).cloned()
    }
}

impl RawBlobStorage for MemoryStorage {
    fn put_original(
        &self,
        key: &str,
        content_sha256: &str,
        content: &[u8],
    ) -> Result<(), StorageError> {
        let mut objects = self.objects.lock().unwrap();
        if let Some(existing) = objects.get(key) {
            let existing_hash = computed_sha256(existing);
            if existing_hash != content_sha256 {
                return Err(StorageError::Unavailable(format!(
                    "immutable object hash mismatch: expected {content_sha256}, found {existing_hash}"
                )));
            }
            return Ok(());
        }
        objects.insert(key.to_string(), content.to_vec());
        self.original_puts.lock().unwrap().push(content.to_vec());
        Ok(())
    }
}

pub struct FailingStorage {
    message: String,
}

impl FailingStorage {
    pub fn new(message: &str) -> Self {
        Self {
            message: message.to_string(),
        }
    }
}

impl RawBlobStorage for FailingStorage {
    fn put_original(
        &self,
        _key: &str,
        _content_sha256: &str,
        _content: &[u8],
    ) -> Result<(), StorageError> {
        Err(StorageError::Unavailable(self.message.clone()))
    }
}

pub struct DisabledStorage;

impl RawBlobStorage for DisabledStorage {
    fn put_original(
        &self,
        _key: &str,
        _content_sha256: &str,
        _content: &[u8],
    ) -> Result<(), StorageError> {
        Err(StorageError::Unavailable("storage is disabled".into()))
    }
}

pub struct WebDavStorage {
    endpoint: String,
    username: String,
    password: String,
}

impl WebDavStorage {
    pub fn new(
        endpoint: impl Into<String>,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            endpoint: endpoint.into(),
            username: username.into(),
            password: password.into(),
        }
    }
}

impl RawBlobStorage for WebDavStorage {
    fn put_original(
        &self,
        key: &str,
        content_sha256: &str,
        content: &[u8],
    ) -> Result<(), StorageError> {
        let mut url = url::Url::parse(&self.endpoint)
            .map_err(|error| StorageError::Unavailable(error.to_string()))?;
        let key = key.trim_start_matches('/');
        url.set_path(&format!("{}/{}", url.path().trim_end_matches('/'), key));
        let client = reqwest::blocking::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .build()
            .map_err(|error| StorageError::Unavailable(error.to_string()))?;
        let existing = client
            .get(url.clone())
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .map_err(|error| StorageError::Unavailable(error.to_string()))?;
        if existing.status().is_success() {
            let bytes = existing
                .bytes()
                .map_err(|error| StorageError::Unavailable(error.to_string()))?;
            let existing_hash = computed_sha256(&bytes);
            if existing_hash != content_sha256 {
                return Err(StorageError::Unavailable(format!(
                    "immutable object hash mismatch: expected {content_sha256}, found {existing_hash}"
                )));
            }
            return Ok(());
        }
        if existing.status() != reqwest::StatusCode::NOT_FOUND {
            return Err(StorageError::Unavailable(format!(
                "cannot inspect existing object: HTTP {}",
                existing.status()
            )));
        }
        let response = client
            .put(url)
            .basic_auth(&self.username, Some(&self.password))
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(content.to_vec())
            .send()
            .map_err(|error| StorageError::Unavailable(error.to_string()))?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(StorageError::Unavailable(format!(
                "HTTP {}",
                response.status()
            )))
        }
    }
}

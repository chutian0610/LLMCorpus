use std::{collections::HashMap, sync::Mutex, time::Duration};

use sha2::{Digest, Sha256};

#[derive(Debug)]
pub enum StorageError {
    ObjectNotFound,
    HashMismatch {
        expected: String,
        found: String,
    },
    TooLarge {
        limit_bytes: u64,
        actual_bytes: Option<u64>,
    },
    Unavailable(String),
    Terminal(String),
}

impl std::error::Error for StorageError {}

impl std::fmt::Display for StorageError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ObjectNotFound => write!(formatter, "object not found"),
            Self::HashMismatch { expected, found } => {
                write!(
                    formatter,
                    "object hash mismatch: expected {expected}, found {found}"
                )
            }
            Self::TooLarge {
                limit_bytes,
                actual_bytes,
            } => match actual_bytes {
                Some(actual_bytes) => write!(
                    formatter,
                    "object exceeds download limit: {actual_bytes} > {limit_bytes} bytes"
                ),
                None => write!(
                    formatter,
                    "object exceeds download limit: {limit_bytes} bytes"
                ),
            },
            Self::Unavailable(message) => write!(formatter, "WebDAV unavailable: {message}"),
            Self::Terminal(message) => write!(formatter, "WebDAV failure is terminal: {message}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawObjectHead {
    pub content_length: Option<u64>,
}

pub trait RawBlobStorage: Send + Sync {
    fn put_original(
        &self,
        key: &str,
        content_sha256: &str,
        content: &[u8],
    ) -> Result<(), StorageError>;

    fn head_original(&self, key: &str) -> Result<Option<RawObjectHead>, StorageError>;

    fn get_original(
        &self,
        key: &str,
        expected_content_sha256: &str,
    ) -> Result<Vec<u8>, StorageError>;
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

impl MemoryStorage {
    fn get_object(&self, key: &str) -> Result<Vec<u8>, StorageError> {
        self.objects
            .lock()
            .unwrap()
            .get(key)
            .cloned()
            .ok_or(StorageError::ObjectNotFound)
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
                return Err(StorageError::HashMismatch {
                    expected: content_sha256.to_string(),
                    found: existing_hash,
                });
            }
            return Ok(());
        }
        objects.insert(key.to_string(), content.to_vec());
        self.original_puts.lock().unwrap().push(content.to_vec());
        Ok(())
    }

    fn head_original(&self, key: &str) -> Result<Option<RawObjectHead>, StorageError> {
        Ok(self
            .objects
            .lock()
            .unwrap()
            .get(key)
            .map(|content| RawObjectHead {
                content_length: Some(u64::try_from(content.len()).unwrap_or(u64::MAX)),
            }))
    }

    fn get_original(
        &self,
        key: &str,
        expected_content_sha256: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let content = self.get_object(key)?;
        let found = computed_sha256(&content);
        if found != expected_content_sha256 {
            return Err(StorageError::HashMismatch {
                expected: expected_content_sha256.to_string(),
                found,
            });
        }
        Ok(content)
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

    fn head_original(&self, _key: &str) -> Result<Option<RawObjectHead>, StorageError> {
        Err(StorageError::Unavailable(self.message.clone()))
    }

    fn get_original(
        &self,
        _key: &str,
        _expected_content_sha256: &str,
    ) -> Result<Vec<u8>, StorageError> {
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

    fn head_original(&self, _key: &str) -> Result<Option<RawObjectHead>, StorageError> {
        Err(StorageError::Unavailable("storage is disabled".into()))
    }

    fn get_original(
        &self,
        _key: &str,
        _expected_content_sha256: &str,
    ) -> Result<Vec<u8>, StorageError> {
        Err(StorageError::Unavailable("storage is disabled".into()))
    }
}

pub struct WebDavStorage {
    endpoint: String,
    username: String,
    password: String,
    max_download_bytes: u64,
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
            max_download_bytes: 256 * 1024 * 1024,
        }
    }

    pub fn with_max_download_bytes(mut self, max_download_bytes: u64) -> Self {
        self.max_download_bytes = max_download_bytes;
        self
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
                return Err(StorageError::HashMismatch {
                    expected: content_sha256.to_string(),
                    found: existing_hash,
                });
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

    fn head_original(&self, key: &str) -> Result<Option<RawObjectHead>, StorageError> {
        let url = self.object_url(key)?;
        let response = Self::blocking_client()?
            .head(url)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .map_err(|error| StorageError::Unavailable(error.to_string()))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err(StorageError::Unavailable(format!(
                "HTTP {}",
                response.status()
            )));
        }
        Ok(Some(RawObjectHead {
            content_length: response.content_length(),
        }))
    }

    fn get_original(
        &self,
        key: &str,
        expected_content_sha256: &str,
    ) -> Result<Vec<u8>, StorageError> {
        let url = self.object_url(key)?;
        let response = Self::blocking_client()?
            .get(url)
            .basic_auth(&self.username, Some(&self.password))
            .send()
            .map_err(|error| StorageError::Unavailable(error.to_string()))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(StorageError::ObjectNotFound);
        }
        if !response.status().is_success() {
            if response.status().is_server_error() {
                return Err(StorageError::Unavailable(format!(
                    "HTTP {}",
                    response.status()
                )));
            }
            return Err(StorageError::Terminal(format!(
                "HTTP {}",
                response.status()
            )));
        }
        if let Some(actual_bytes) = response.content_length()
            && actual_bytes > self.max_download_bytes
        {
            return Err(StorageError::TooLarge {
                limit_bytes: self.max_download_bytes,
                actual_bytes: Some(actual_bytes),
            });
        }
        let bytes = response
            .bytes()
            .map_err(|error| StorageError::Unavailable(error.to_string()))?;
        if u64::try_from(bytes.len()).map_err(|_| StorageError::TooLarge {
            limit_bytes: self.max_download_bytes,
            actual_bytes: None,
        })? > self.max_download_bytes
        {
            return Err(StorageError::TooLarge {
                limit_bytes: self.max_download_bytes,
                actual_bytes: Some(u64::try_from(bytes.len()).unwrap_or(self.max_download_bytes)),
            });
        }
        let found = computed_sha256(&bytes);
        if found != expected_content_sha256 {
            return Err(StorageError::HashMismatch {
                expected: expected_content_sha256.to_string(),
                found,
            });
        }
        Ok(bytes.to_vec())
    }
}

impl WebDavStorage {
    fn object_url(&self, key: &str) -> Result<url::Url, StorageError> {
        let mut url = url::Url::parse(&self.endpoint)
            .map_err(|error| StorageError::Unavailable(error.to_string()))?;
        let key = key.trim_start_matches('/');
        url.set_path(&format!("{}/{}", url.path().trim_end_matches('/'), key));
        Ok(url)
    }

    fn blocking_client() -> Result<reqwest::blocking::Client, StorageError> {
        reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|error| StorageError::Unavailable(error.to_string()))
    }
}

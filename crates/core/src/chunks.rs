use std::fmt;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::{
    ids::StableId,
    repo::{ConfigError, other_error},
    runtime::RuntimeStore,
};

pub const CHUNKING_ALGORITHM: &str = "markdown-headings-v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkRecord {
    pub chunk_id: String,
    pub chunk_set_id: String,
    pub original_raw_id: String,
    pub readable_raw_id: String,
    pub ordinal: u32,
    pub heading_path: Vec<String>,
    pub byte_start: u64,
    pub byte_end: u64,
    pub content_sha256: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChunkSetRecord {
    pub chunk_set_id: String,
    pub original_raw_id: String,
    pub readable_raw_id: String,
    pub algorithm: String,
    pub source_sha256: String,
    pub created_at: String,
    pub chunk_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkSetManifest {
    pub api_version: u32,
    pub chunk_set_id: String,
    pub original_raw_id: String,
    pub readable_raw_id: String,
    pub algorithm: String,
    pub source_sha256: String,
    pub created_at: String,
    pub chunks: Vec<ChunkRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkDraft {
    pub chunk_id: String,
    pub ordinal: u32,
    pub heading_path: Vec<String>,
    pub byte_start: u64,
    pub byte_end: u64,
    pub content_sha256: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationReference {
    pub chunk_set_id: String,
    pub chunk_id: String,
    pub content_sha256: String,
}

#[derive(Debug, Error)]
pub enum CitationValidationError {
    #[error("invalid citation reference: {0}")]
    Invalid(String),
    #[error("duplicate citation reference: chunk set {chunk_set_id}, chunk {chunk_id}")]
    Duplicate {
        chunk_set_id: String,
        chunk_id: String,
    },
    #[error("citation chunk set {chunk_set_id}, chunk {chunk_id} does not resolve")]
    Missing {
        chunk_set_id: String,
        chunk_id: String,
    },
    #[error("citation lineage is invalid for chunk set {chunk_set_id}, chunk {chunk_id}: {reason}")]
    Lineage {
        chunk_set_id: String,
        chunk_id: String,
        reason: String,
    },
    #[error(
        "citation hash mismatch for chunk set {chunk_set_id}, chunk {chunk_id}: expected {expected}, found {found}"
    )]
    HashMismatch {
        chunk_set_id: String,
        chunk_id: String,
        expected: String,
        found: String,
    },
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl ChunkSetManifest {
    pub fn new(
        original_raw_id: &str,
        readable_raw_id: &str,
        chunk_set_id: &StableId,
        source: &str,
        created_at: impl Into<String>,
    ) -> Result<Self, ConfigError> {
        let original = StableId::parse(original_raw_id, "raw_")?;
        let _readable = StableId::parse(readable_raw_id, "raw_")?;
        let drafts = segment_markdown(&original, chunk_set_id, source)?;
        Ok(Self {
            api_version: 1,
            chunk_set_id: chunk_set_id.as_str().to_string(),
            original_raw_id: original_raw_id.to_string(),
            readable_raw_id: readable_raw_id.to_string(),
            algorithm: CHUNKING_ALGORITHM.to_string(),
            source_sha256: content_hash(source.as_bytes()),
            created_at: created_at.into(),
            chunks: drafts
                .into_iter()
                .map(|draft| ChunkRecord {
                    chunk_id: draft.chunk_id,
                    chunk_set_id: chunk_set_id.as_str().to_string(),
                    original_raw_id: original_raw_id.to_string(),
                    readable_raw_id: readable_raw_id.to_string(),
                    ordinal: draft.ordinal,
                    heading_path: draft.heading_path,
                    byte_start: draft.byte_start,
                    byte_end: draft.byte_end,
                    content_sha256: draft.content_sha256,
                    text: draft.text,
                })
                .collect(),
        })
    }

    pub fn summary(&self) -> ChunkSetRecord {
        ChunkSetRecord {
            chunk_set_id: self.chunk_set_id.clone(),
            original_raw_id: self.original_raw_id.clone(),
            readable_raw_id: self.readable_raw_id.clone(),
            algorithm: self.algorithm.clone(),
            source_sha256: self.source_sha256.clone(),
            created_at: self.created_at.clone(),
            chunk_count: self.chunks.len() as u32,
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.api_version != 1
            || self.algorithm.trim().is_empty()
            || self.created_at.trim().is_empty()
            || self.chunks.is_empty()
        {
            return Err(other_error(
                "chunk manifest has invalid metadata or no chunks",
            ));
        }
        for (index, chunk) in self.chunks.iter().enumerate() {
            if chunk.ordinal != index as u32 + 1
                || chunk.chunk_set_id != self.chunk_set_id
                || chunk.original_raw_id != self.original_raw_id
                || chunk.readable_raw_id != self.readable_raw_id
                || chunk.byte_start >= chunk.byte_end
                || chunk.text.trim().is_empty()
                || chunk.content_sha256 != normalized_content_hash(&chunk.text)
            {
                return Err(other_error(format!(
                    "chunk manifest entry {} violates chunk invariants",
                    index + 1
                )));
            }
        }
        Ok(())
    }
}

pub fn segment_markdown(
    raw_id: &StableId,
    chunk_set_id: &StableId,
    source: &str,
) -> Result<Vec<ChunkDraft>, ConfigError> {
    let mut drafts = Vec::new();
    let mut headings = Vec::new();
    let mut paragraph: Option<(usize, usize)> = None;
    let mut fence: Option<(char, usize)> = None;
    let mut position = 0_usize;
    let flush = |drafts: &mut Vec<ChunkDraft>,
                 headings: &[String],
                 paragraph: &mut Option<(usize, usize)>,
                 _position: usize|
     -> Result<(), ConfigError> {
        let Some((start, end)) = paragraph.take() else {
            return Ok(());
        };
        let text = source
            .get(start..end)
            .ok_or_else(|| other_error("chunk byte range is not valid UTF-8"))?
            .trim()
            .to_string();
        if text.is_empty() {
            return Ok(());
        }
        let ordinal = drafts.len() as u32 + 1;
        let identity = format!("{}:{}:{}:{}", raw_id, chunk_set_id, ordinal, text);
        let chunk_id = StableId::deterministic("chunk_", identity.as_bytes())?;
        drafts.push(ChunkDraft {
            chunk_id: chunk_id.as_str().to_string(),
            ordinal,
            heading_path: headings.to_vec(),
            byte_start: start as u64,
            byte_end: end as u64,
            content_sha256: normalized_content_hash(&text),
            text,
        });
        Ok(())
    };

    for line in source.split_inclusive(['\n']) {
        let line_start = position;
        let rendered = line.trim_end_matches(['\n', '\r']);
        let line_end = line_start + rendered.len();
        position += line.len();
        let trimmed = rendered.trim();
        if let Some(marker) = fence_marker(trimmed) {
            if fence.is_none() {
                let start = paragraph.map_or(line_start, |(start, _)| start);
                paragraph = Some((start, line_end));
                fence = Some(marker);
                continue;
            }
            if fence == Some(marker) {
                let start = paragraph.map_or(line_start, |(start, _)| start);
                paragraph = Some((start, line_end));
                fence = None;
                continue;
            }
        }
        if fence.is_none()
            && let Some(level) = heading_level(trimmed)
        {
            flush(&mut drafts, &headings, &mut paragraph, position)?;
            headings.truncate(level.saturating_sub(1));
            headings.push(heading_text(trimmed).to_string());
        } else if trimmed.is_empty() {
            flush(&mut drafts, &headings, &mut paragraph, position)?;
        } else {
            let start = paragraph.map_or(line_start, |(start, _)| start);
            let end = line_end;
            paragraph = Some((start, end));
        }
    }
    flush(&mut drafts, &headings, &mut paragraph, position)?;
    Ok(drafts)
}

pub fn normalized_content_hash(text: &str) -> String {
    content_hash(normalized_text(text).as_bytes())
}

/// Returns the SHA-256 hex digest of the given content.
pub fn content_hash(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(content);
    format!("{:x}", hasher.finalize())
}

fn normalized_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn heading_level(line: &str) -> Option<usize> {
    let hashes = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = line.get(hashes..)?;
    if rest.starts_with(' ') || rest.starts_with('\t') {
        Some(hashes)
    } else {
        None
    }
}

fn fence_marker(line: &str) -> Option<(char, usize)> {
    let marker = line.chars().next()?;
    if marker != '`' && marker != '~' {
        return None;
    }
    let length = line
        .chars()
        .take_while(|character| *character == marker)
        .count();
    (length >= 3).then_some((marker, length))
}

fn heading_text(line: &str) -> &str {
    let line = line.trim_start_matches('#').trim();
    let closing = line.trim_end_matches('#').trim_end();
    if closing.is_empty() { line } else { closing }
}

fn normalize_hash(value: &str) -> Result<String, CitationValidationError> {
    let value = value.strip_prefix("sha256:").unwrap_or(value);
    let value = value.to_ascii_lowercase();
    if value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(value)
    } else {
        Err(CitationValidationError::Invalid(format!(
            "content_sha256 must be a SHA-256 hex digest: {value}"
        )))
    }
}

impl RuntimeStore {
    pub fn save_chunk_set(&self, manifest: &ChunkSetManifest) -> Result<(), ConfigError> {
        manifest.validate()?;
        let mut connection = self.connection.lock().map_err(|_| lock_error())?;
        let transaction = transaction(&mut connection)?;
        let existing = transaction
            .query_row(
                "SELECT chunk_set_id, original_raw_id, readable_raw_id, algorithm, source_sha256, created_at, chunk_count FROM chunk_sets WHERE chunk_set_id = ?1",
                [&manifest.chunk_set_id],
                map_chunk_set,
            )
            .optional()
            .map_err(other_error)?;
        if let Some(existing) = existing {
            let existing_chunks = load_chunks_in_set(&transaction, &manifest.chunk_set_id)?;
            if existing == manifest.summary() && existing_chunks == manifest.chunks {
                transaction.commit().map_err(other_error)?;
                return Ok(());
            }
            return Err(other_error(format!(
                "Chunk Set {} is immutable and cannot be changed",
                manifest.chunk_set_id
            )));
        }

        transaction
            .execute(
                "INSERT INTO chunk_sets (chunk_set_id, original_raw_id, readable_raw_id, algorithm, source_sha256, created_at, chunk_count) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    manifest.chunk_set_id,
                    manifest.original_raw_id,
                    manifest.readable_raw_id,
                    manifest.algorithm,
                    manifest.source_sha256,
                    manifest.created_at,
                    manifest.chunks.len() as u32
                ],
            )
            .map_err(other_error)?;
        for chunk in &manifest.chunks {
            let headings = serde_json::to_string(&chunk.heading_path).map_err(other_error)?;
            transaction
                .execute(
                    "INSERT INTO chunks (chunk_id, chunk_set_id, original_raw_id, readable_raw_id, ordinal, heading_path_json, byte_start, byte_end, content_sha256, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                    params![
                        chunk.chunk_id,
                        chunk.chunk_set_id,
                        chunk.original_raw_id,
                        chunk.readable_raw_id,
                        chunk.ordinal,
                        headings,
                        chunk.byte_start,
                        chunk.byte_end,
                        chunk.content_sha256,
                        chunk.text
                    ],
                )
                .map_err(other_error)?;
        }
        transaction.commit().map_err(other_error)
    }

    pub fn list_chunk_sets(&self) -> Result<Vec<ChunkSetRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT chunk_set_id, original_raw_id, readable_raw_id, algorithm, source_sha256, created_at, chunk_count FROM chunk_sets ORDER BY created_at, chunk_set_id")
            .map_err(other_error)?;
        statement
            .query_map([], map_chunk_set)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn chunk_sets_for_raw(&self, raw_id: &str) -> Result<Vec<ChunkSetRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT chunk_set_id, original_raw_id, readable_raw_id, algorithm, source_sha256, created_at, chunk_count FROM chunk_sets WHERE original_raw_id = ?1 ORDER BY created_at DESC, chunk_set_id DESC")
            .map_err(other_error)?;
        statement
            .query_map([raw_id], map_chunk_set)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn list_chunks(&self) -> Result<Vec<ChunkRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection.prepare("SELECT chunk_id, chunk_set_id, original_raw_id, readable_raw_id, ordinal, heading_path_json, byte_start, byte_end, content_sha256, text FROM chunks ORDER BY chunk_set_id, ordinal").map_err(other_error)?;
        statement
            .query_map([], map_chunk)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn chunks_for_set(&self, chunk_set_id: &str) -> Result<Vec<ChunkRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        let mut statement = connection
            .prepare("SELECT chunk_id, chunk_set_id, original_raw_id, readable_raw_id, ordinal, heading_path_json, byte_start, byte_end, content_sha256, text FROM chunks WHERE chunk_set_id = ?1 ORDER BY ordinal")
            .map_err(other_error)?;
        statement
            .query_map([chunk_set_id], map_chunk)
            .map_err(other_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(other_error)
    }

    pub fn get_chunk(&self, chunk_id: &str) -> Result<Option<ChunkRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT chunk_id, chunk_set_id, original_raw_id, readable_raw_id, ordinal, heading_path_json, byte_start, byte_end, content_sha256, text FROM chunks WHERE chunk_id = ?1",
                [chunk_id],
                map_chunk,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn get_chunk_set(&self, chunk_set_id: &str) -> Result<Option<ChunkSetRecord>, ConfigError> {
        let connection = self.connection.lock().map_err(|_| lock_error())?;
        connection
            .query_row(
                "SELECT chunk_set_id, original_raw_id, readable_raw_id, algorithm, source_sha256, created_at, chunk_count FROM chunk_sets WHERE chunk_set_id = ?1",
                [chunk_set_id],
                map_chunk_set,
            )
            .optional()
            .map_err(other_error)
    }

    pub fn validate_citations(
        &self,
        references: &[CitationReference],
    ) -> Result<(), CitationValidationError> {
        let mut unique = std::collections::HashSet::new();
        for reference in references {
            StableId::parse(&reference.chunk_set_id, "chunkset_")
                .map_err(|error| CitationValidationError::Invalid(error.to_string()))?;
            StableId::parse(&reference.chunk_id, "chunk_")
                .map_err(|error| CitationValidationError::Invalid(error.to_string()))?;
            let expected_hash = normalize_hash(&reference.content_sha256)?;
            if !unique.insert((reference.chunk_set_id.clone(), reference.chunk_id.clone())) {
                return Err(CitationValidationError::Duplicate {
                    chunk_set_id: reference.chunk_set_id.clone(),
                    chunk_id: reference.chunk_id.clone(),
                });
            }
            let chunk = self
                .get_chunk(&reference.chunk_id)
                .map_err(|error| CitationValidationError::Internal(error.into()))?;
            let Some(chunk) = chunk else {
                return Err(CitationValidationError::Missing {
                    chunk_set_id: reference.chunk_set_id.clone(),
                    chunk_id: reference.chunk_id.clone(),
                });
            };
            if chunk.chunk_set_id != reference.chunk_set_id {
                return Err(CitationValidationError::Missing {
                    chunk_set_id: reference.chunk_set_id.clone(),
                    chunk_id: reference.chunk_id.clone(),
                });
            }
            if normalized_content_hash(&chunk.text) != expected_hash {
                return Err(CitationValidationError::HashMismatch {
                    chunk_set_id: reference.chunk_set_id.clone(),
                    chunk_id: reference.chunk_id.clone(),
                    expected: normalized_content_hash(&chunk.text),
                    found: expected_hash,
                });
            }
            let chunk_set = self
                .get_chunk_set(&reference.chunk_set_id)
                .map_err(|error| CitationValidationError::Internal(error.into()))?;
            let Some(chunk_set) = chunk_set else {
                return Err(CitationValidationError::Missing {
                    chunk_set_id: reference.chunk_set_id.clone(),
                    chunk_id: reference.chunk_id.clone(),
                });
            };
            let original_raw = self
                .get_raw(&chunk.original_raw_id)
                .map_err(|error| CitationValidationError::Internal(error.into()))?;
            let readable_raw = self
                .get_raw(&chunk.readable_raw_id)
                .map_err(|error| CitationValidationError::Internal(error.into()))?;
            if original_raw.is_none()
                || readable_raw.is_none()
                || original_raw.as_ref().unwrap().content_sha256 != chunk_set.source_sha256
                || readable_raw.as_ref().unwrap().content_sha256 != chunk_set.source_sha256
            {
                return Err(CitationValidationError::Lineage {
                    chunk_set_id: reference.chunk_set_id.clone(),
                    chunk_id: reference.chunk_id.clone(),
                    reason: "chunk does not resolve to matching Readable and Original Raw"
                        .to_string(),
                });
            }
        }
        Ok(())
    }
}

fn map_chunk_set(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChunkSetRecord> {
    Ok(ChunkSetRecord {
        chunk_set_id: row.get(0)?,
        original_raw_id: row.get(1)?,
        readable_raw_id: row.get(2)?,
        algorithm: row.get(3)?,
        source_sha256: row.get(4)?,
        created_at: row.get(5)?,
        chunk_count: row.get(6)?,
    })
}

fn map_chunk(row: &rusqlite::Row<'_>) -> rusqlite::Result<ChunkRecord> {
    let headings: String = row.get(5)?;
    Ok(ChunkRecord {
        chunk_id: row.get(0)?,
        chunk_set_id: row.get(1)?,
        original_raw_id: row.get(2)?,
        readable_raw_id: row.get(3)?,
        ordinal: row.get(4)?,
        heading_path: serde_json::from_str(&headings).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                5,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?,
        byte_start: row.get::<_, i64>(6)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                6,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        byte_end: row.get::<_, i64>(7)?.try_into().map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                7,
                rusqlite::types::Type::Integer,
                Box::new(error),
            )
        })?,
        content_sha256: row.get(8)?,
        text: row.get(9)?,
    })
}

fn load_chunks_in_set(
    connection: &rusqlite::Connection,
    chunk_set_id: &str,
) -> Result<Vec<ChunkRecord>, ConfigError> {
    let mut statement = connection.prepare("SELECT chunk_id, chunk_set_id, original_raw_id, readable_raw_id, ordinal, heading_path_json, byte_start, byte_end, content_sha256, text FROM chunks WHERE chunk_set_id = ?1 ORDER BY ordinal").map_err(other_error)?;
    statement
        .query_map([chunk_set_id], map_chunk)
        .map_err(other_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(other_error)
}

fn transaction(
    connection: &mut rusqlite::Connection,
) -> Result<rusqlite::Transaction<'_>, ConfigError> {
    connection.transaction().map_err(other_error)
}

fn lock_error() -> ConfigError {
    ConfigError::Invalid("runtime index lock is unavailable".into())
}

impl fmt::Display for ChunkSetRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.chunk_set_id)
    }
}

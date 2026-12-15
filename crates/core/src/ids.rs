use std::fmt;

use sha2::Digest;

use ulid::Ulid;

const FORBIDDEN_ULID_CHARACTERS: &[u8] = b"ILOU";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct StableId {
    value: String,
}

impl StableId {
    pub fn generate(prefix: &str) -> Result<Self, crate::repo::ConfigError> {
        if !is_valid_prefix(prefix) {
            return Err(crate::repo::ConfigError::Invalid(format!(
                "invalid Stable ID prefix: {prefix}"
            )));
        }
        Ok(Self {
            value: format!("{prefix}{}", Ulid::new()),
        })
    }

    pub fn deterministic(prefix: &str, identity: &[u8]) -> Result<Self, crate::repo::ConfigError> {
        if !is_valid_prefix(prefix) {
            return Err(crate::repo::ConfigError::Invalid(format!(
                "invalid Stable ID prefix: {prefix}"
            )));
        }
        let mut hasher = sha2::Sha256::new();
        hasher.update(prefix);
        hasher.update([0]);
        hasher.update(identity);
        let digest = hasher.finalize();
        let mut timestamp_bytes = [0_u8; 8];
        timestamp_bytes[2..].copy_from_slice(&digest[..6]);
        let timestamp_ms = u64::from_be_bytes(timestamp_bytes);
        let mut randomness_bytes = [0_u8; 16];
        randomness_bytes[6..].copy_from_slice(&digest[16..26]);
        let randomness = u128::from_be_bytes(randomness_bytes);
        Ok(Self {
            value: format!(
                "{prefix}{}",
                ulid::Ulid::from_parts(timestamp_ms, randomness)
            ),
        })
    }

    pub fn parse(
        value: impl AsRef<str>,
        expected_prefix: &str,
    ) -> Result<Self, crate::repo::ConfigError> {
        let value = value.as_ref();
        let Some(encoded) = value.strip_prefix(expected_prefix) else {
            return Err(crate::repo::ConfigError::Invalid(format!(
                "Stable ID {value} does not use prefix {expected_prefix}"
            )));
        };
        if encoded.len() != 26
            || !encoded.bytes().all(|byte| {
                byte.is_ascii_alphanumeric()
                    && !FORBIDDEN_ULID_CHARACTERS.contains(&byte.to_ascii_uppercase())
            })
        {
            return Err(crate::repo::ConfigError::Invalid(format!(
                "Stable ID {value} is not a valid typed ULID"
            )));
        }
        Ulid::from_string(encoded).map_err(|_| {
            crate::repo::ConfigError::Invalid(format!("Stable ID {value} is invalid"))
        })?;
        Ok(Self {
            value: value.to_string(),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.value
    }
}

impl fmt::Display for StableId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.value)
    }
}

fn is_valid_prefix(prefix: &str) -> bool {
    prefix.ends_with('_')
        && prefix.len() > 1
        && prefix[..prefix.len() - 1]
            .chars()
            .all(|char| char.is_ascii_lowercase() || char.is_ascii_digit())
}

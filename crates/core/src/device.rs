use std::path::Path;

use crate::ids::StableId;
use crate::repo::{ConfigError, other_error};

pub const DEVICE_ID_PREFIX: &str = "device_";
const DEVICE_ID_FILE: &str = "device-id";

pub fn ensure_device_identity(runtime_home: &Path) -> Result<String, ConfigError> {
    let path = runtime_home.join(DEVICE_ID_FILE);
    if let Ok(existing) = std::fs::read_to_string(&path) {
        let device_id = existing.trim();
        StableId::parse(device_id, DEVICE_ID_PREFIX)?;
        return Ok(device_id.to_string());
    }

    let device_id = format!("{DEVICE_ID_PREFIX}{}", ulid::Ulid::new());
    StableId::parse(&device_id, DEVICE_ID_PREFIX)?;
    let temporary_path = runtime_home.join(format!("{DEVICE_ID_FILE}.tmp"));
    std::fs::write(&temporary_path, format!("{device_id}\n")).map_err(other_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&temporary_path, std::fs::Permissions::from_mode(0o600))
            .map_err(other_error)?;
    }
    std::fs::rename(&temporary_path, &path).map_err(other_error)?;
    Ok(device_id)
}

pub fn validate_device_identity(device_id: &str) -> Result<(), ConfigError> {
    StableId::parse(device_id, DEVICE_ID_PREFIX).map(|_| ())
}

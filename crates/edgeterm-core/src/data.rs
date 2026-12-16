//! Reading and validating EdgeTerm data files.

use std::io::Read as _;
use std::path::Path;

use crate::error::{AppError, Result};
use crate::model::{APP_DATA_EXTENSION, AppData};
use crate::store;

const MAX_APP_DATA_BYTES: u64 = 64 * 1024 * 1024;

pub fn read_bounded_json(path: &Path) -> Result<String> {
    let file = std::fs::File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(AppError::new("not a regular EdgeTerm data file"));
    }
    if metadata.len() > MAX_APP_DATA_BYTES {
        return Err(AppError::new(format!(
            "EdgeTerm data file is larger than {} MiB",
            MAX_APP_DATA_BYTES / 1024 / 1024
        )));
    }
    let mut bytes = Vec::new();
    file.take(MAX_APP_DATA_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_APP_DATA_BYTES {
        return Err(AppError::new("EdgeTerm data file is too large"));
    }
    String::from_utf8(bytes)
        .map_err(|_| AppError::new("not an EdgeTerm data file: expected UTF-8 JSON"))
}

pub fn require_data_file_path(path: &str) -> Result<()> {
    let path = crate::local_scope::checked_absolute(path)
        .map_err(|error| AppError::new(format!("not an EdgeTerm data file: {error}")))?;
    if store::is_data_file_path(&path) {
        Ok(())
    } else {
        Err(AppError::new(format!(
            "not an EdgeTerm data file: expected a .{APP_DATA_EXTENSION} file"
        )))
    }
}

pub fn read_app_data(path: String) -> Result<AppData> {
    require_data_file_path(&path)?;
    let raw = read_bounded_json(Path::new(&path))?;
    let mut data: AppData = serde_json::from_str(&raw)
        .map_err(|error| AppError::new(format!("not an EdgeTerm data file: {error}")))?;
    store::validate_app_data(&data)?;
    data.profiles = data
        .profiles
        .into_iter()
        .map(store::redact_profile)
        .collect();
    Ok(data)
}

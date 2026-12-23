//! A password from the configuration: its value, or the file that holds it.

use std::path::{Path, PathBuf};

use crate::config::audit::Secret;

/// Where a password comes from.
#[derive(Debug)]
pub enum Password {
    Value(Secret),
    /// Read each time it is needed, so a changed one is used at once.
    File(PathBuf),
}

impl Password {
    /// The one of `value` and `file` that is set. Logs a warning naming `key` when others may read the file.
    #[must_use]
    pub fn of(value: Option<&Secret>, file: Option<&Path>, key: &str) -> Option<Self> {
        if let Some(value) = value {
            return Some(Self::Value(value.clone()));
        }
        let file = file?;
        if let Some(warning) = super::exposure_warning(file, key) {
            tracing::warn!("{warning}");
        }
        Some(Self::File(file.to_owned()))
    }

    /// The password, without the line end of its file.
    ///
    /// # Errors
    ///
    /// The file cannot be read.
    pub fn read(&self) -> Result<String, String> {
        match self {
            Self::Value(secret) => Ok(secret.0.clone()),
            Self::File(file) => std::fs::read_to_string(file)
                .map(|text| text.trim_end_matches(['\r', '\n']).to_owned())
                .map_err(|err| format!("cannot read password_file: {err}")),
        }
    }
}

#[cfg(test)]
mod tests;

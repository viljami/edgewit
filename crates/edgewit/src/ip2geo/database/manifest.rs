//! The file that an endpoint has: where the database is, how old, and for how long it may be used.

use serde_json::Value;

/// What a manifest says. Other fields are passed over, as in OpenSearch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// Where the archive with the database is.
    pub url: String,
    /// The name of the table in the archive.
    pub db_name: String,
    /// It changes when the database does.
    pub sha256_hash: String,
    /// For how many days after a check the database may be used; for ever without it.
    pub valid_for_in_days: Option<i64>,
    /// In milliseconds since 1970.
    pub updated_at: i64,
    pub provider: String,
}

impl Manifest {
    /// Reads `bytes`.
    ///
    /// # Errors
    ///
    /// They are no object, or a field is missing or has a value of another type.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let read: Value = serde_json::from_slice(bytes).map_err(|err| err.to_string())?;
        if !read.is_object() {
            return Err("[datasource_manifest] Expected START_OBJECT".to_owned());
        }
        let text = |name: &str| match &read[name] {
            Value::Null => Err(format!("Required [{name}]")),
            Value::String(text) => Ok(text.clone()),
            _ => Err(wrong(name)),
        };
        let number = |name: &str| match &read[name] {
            Value::Null => Ok(None),
            Value::String(text) => text.parse().map(Some).map_err(|_| wrong(name)),
            value => value.as_i64().map(Some).ok_or_else(|| wrong(name)),
        };
        let updated_at = "updated_at_in_epoch_milli";
        Ok(Self {
            url: text("url")?,
            db_name: text("db_name")?,
            sha256_hash: text("sha256_hash")?,
            valid_for_in_days: number("valid_for_in_days")?,
            updated_at: number(updated_at)?.ok_or_else(|| format!("Required [{updated_at}]"))?,
            provider: text("provider")?,
        })
    }
}

fn wrong(name: &str) -> String {
    format!("[datasource_manifest] failed to parse field [{name}]")
}

#[cfg(test)]
mod tests;

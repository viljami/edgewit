//! What the object stores share (ADR 0069): a repository's `base_path` in its bucket or container, its settings, and
//! the refusal of secrets among them.

use std::time::{Duration, SystemTime};

use edgewit_core::{
    error::IndexError,
    snapshot::{Repository, repository_error, store::Object},
};

/// Where a repository's objects are in its bucket or container: under `base_path`, without slashes at either end;
/// empty for the root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BasePath(String);

impl BasePath {
    pub fn new(setting: &str) -> Self {
        Self(setting.trim_matches('/').to_owned())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The object name of a store key.
    pub fn name(&self, key: &str) -> String {
        match (self.0.is_empty(), key.is_empty()) {
            (true, _) => key.to_owned(),
            (false, true) => self.0.clone(),
            (false, false) => format!("{}/{key}", self.0),
        }
    }

    /// The store key of an object name; `None` for one outside `base_path`.
    pub fn key<'a>(&self, name: &'a str) -> Option<&'a str> {
        if self.0.is_empty() {
            Some(name)
        } else {
            name.strip_prefix(self.0.as_str())
                .and_then(|rest| rest.strip_prefix('/'))
        }
    }

    /// The listing prefix of the store key `prefix`: everything under it.
    pub fn under(&self, prefix: &str) -> String {
        let name = self.name(prefix);
        if name.is_empty() {
            name
        } else {
            format!("{name}/")
        }
    }

    /// The listed objects (name, size, last change) under `base_path` as store objects, sorted by key. A last change
    /// `modified` cannot read is the epoch.
    pub fn objects(
        &self,
        listed: Vec<(String, u64, String)>,
        modified: impl Fn(&str) -> Option<jiff::Timestamp>,
    ) -> Vec<Object> {
        let mut objects: Vec<Object> = listed
            .into_iter()
            .filter_map(|(name, size, changed)| {
                let key = self.key(&name)?.to_owned();
                let modified = modified(&changed).map_or(SystemTime::UNIX_EPOCH, |at| {
                    let millis = u64::try_from(at.as_millisecond()).unwrap_or(0);
                    SystemTime::UNIX_EPOCH + Duration::from_millis(millis)
                });
                Some(Object {
                    key,
                    size,
                    modified,
                })
            })
            .collect();
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        objects
    }
}

/// The names right under the listing prefix `under`, from the common prefixes of a delimited listing; sorted.
pub fn children(under: &str, prefixes: &[String]) -> Vec<String> {
    let mut names: Vec<String> = prefixes
        .iter()
        .filter_map(|common| common.strip_prefix(under))
        .map(|name| name.trim_end_matches('/').to_owned())
        .filter(|name| !name.is_empty())
        .collect();
    names.sort();
    names
}

/// A repository's string setting; empty when it has none.
pub fn setting(repository: &Repository, key: &str) -> String {
    repository
        .settings
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Refuses the repository `name` when one of `secrets` is among its settings, which go into the cluster state:
/// credentials come from the environment `variables` named.
///
/// # Errors
///
/// A `repository_exception` naming the first secret found.
pub fn refuse_secrets(
    name: &str,
    repository: &Repository,
    secrets: &[&str],
    variables: &str,
) -> Result<(), IndexError> {
    match secrets
        .iter()
        .find(|key| repository.settings.contains_key(**key))
    {
        Some(secret) => Err(repository_error(
            name,
            &format!(
                "setting [{secret}] is insecure: credentials are not repository settings, set {variables} on every \
                 node"
            ),
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;

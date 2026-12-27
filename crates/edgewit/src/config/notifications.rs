//! `notifications.*` (ADR 0194): how a node signs in at mail servers, whom it trusts, and where it never sends. The
//! channels come from the API, which never sees a mail server's password.

use std::{collections::BTreeMap, path::Path, path::PathBuf};

use serde::Deserialize;

use super::{audit::Secret, forward::valid_name};

/// The variables of the accounts: `EDGEWIT_NOTIFICATIONS__EMAIL__<NAME>__<FIELD>`.
const PREFIX: &str = "EDGEWIT_NOTIFICATIONS__EMAIL__";

const FIELDS: &[&str] = &["host", "username", "password", "password_file"];

/// What a list of hosts may hold.
pub(super) const HOSTS: &str = "lists hosts, addresses, and networks such as 10.0.0.0/8";

/// Whether an entry of a list of hosts is neither a host nor a network.
pub(super) fn is_wrong(hosts: &[String]) -> bool {
    hosts.iter().any(|entry| {
        entry.is_empty() || (entry.contains('/') && edgewit_core::ip::cidr(entry).is_none())
    })
}

/// `notifications.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    /// Authorities, PEM, that are trusted besides the system's.
    pub ca_file: Option<PathBuf>,
    /// The hosts, addresses and networks (`10.0.0.0/8`) that nothing is sent to.
    pub host_deny_list: Vec<String>,
    /// How to sign in at a mail server, by the name of its `smtp_account`.
    pub email: BTreeMap<String, Account>,
}

/// The login at one mail server.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    /// The mail server that gets the login. Channels come from the API, so without it whoever may write them could have
    /// the password sent to a server of their own.
    pub host: Option<String>,
    pub username: Option<String>,
    pub password: Option<Secret>,
    /// A file that holds the password, read again for every mail, so it can be changed while the node runs.
    pub password_file: Option<PathBuf>,
}

impl Account {
    /// Why this login cannot work: the field at fault and the reason.
    fn check(&self, data_dir: &Path) -> Option<(&'static str, &'static str)> {
        if self.password.is_some() && self.password_file.is_some() {
            return Some(("password_file", "and password cannot both be set"));
        }
        let password = self.password.is_some() || self.password_file.is_some();
        if !password || self.username.is_none() || self.host.is_none() {
            return Some(("host", ", a username and a password are set together"));
        }
        let file = self.password_file.as_ref();
        file.is_some_and(|file| file.starts_with(data_dir))
            .then_some(("password_file", "must be outside data_dir"))
    }
}

impl Notifications {
    /// Why these settings cannot work: the key at fault and the reason.
    #[must_use]
    pub fn check(&self, data_dir: &Path) -> Option<(String, String)> {
        if is_wrong(&self.host_deny_list) {
            return Some(("notifications.host_deny_list".to_owned(), HOSTS.to_owned()));
        }
        self.email.iter().find_map(|(name, account)| {
            let (field, reason) = account.check(data_dir)?;
            Some((
                format!("notifications.email.{name}.{field}"),
                reason.to_owned(),
            ))
        })
    }
}

/// The dotted key the variable `var` sets: `EDGEWIT_NOTIFICATIONS__EMAIL__OPS__USERNAME` is
/// `notifications.email.ops.username`.
pub(super) fn key(var: &str) -> Option<String> {
    let (name, field) = var.strip_prefix(PREFIX)?.rsplit_once("__")?;
    let (name, field) = (name.to_lowercase(), field.to_lowercase());
    (valid_name(&name) && FIELDS.contains(&field.as_str()))
        .then(|| format!("notifications.email.{name}.{field}"))
}

#[cfg(test)]
mod tests;

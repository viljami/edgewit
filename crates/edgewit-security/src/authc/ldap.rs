//! Users and roles in a directory, LDAP or Active Directory: the settings of the security plugin's `ldap` backends, and
//! what they make of the entries that the directory answers with.
//! <https://docs.opensearch.org/latest/security/authentication-backends/ldap/>

mod settings;

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::{self, Write as _},
    path::Path,
    time::Duration,
};

use serde_json::{Map, Value};

use self::settings::Settings;
use super::source::Tls;
use crate::{pattern::Patterns, user::User};

/// The directory servers and how to reach them.
#[derive(Clone)]
pub struct Server {
    /// `ldap://` or `ldaps://` addresses, tried in order.
    pub urls: Vec<String>,
    /// Whether an `ldap://` connection turns to TLS before anything else is said.
    pub start_tls: bool,
    pub tls: Tls,
    /// Who searches the directory; nobody in particular without it.
    pub bind: Option<(String, String)>,
    pub connect_timeout: Duration,
    /// None is no limit.
    pub response_timeout: Option<Duration>,
}

/// Never the password.
impl fmt::Debug for Server {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Server({:?}, {:?})",
            self.urls,
            self.bind.as_ref().map(|(name, _)| name)
        )
    }
}

/// A place in the directory to search in, and a filter with `{0}`, `{1}` and `{2}` in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base {
    pub base: String,
    pub filter: String,
}

impl Base {
    /// The filter with `values` in the places of `{0}`, `{1}` and `{2}`. No value can change what the filter means.
    #[must_use]
    pub fn filter(&self, values: &[&str]) -> String {
        let mut filter = String::new();
        let mut rest = self.filter.as_str();
        while let Some(at) = rest.find('{') {
            filter.push_str(&rest[..at]);
            rest = &rest[at..];
            let place = (0..=2).find(|place| rest.starts_with(&format!("{{{place}}}")));
            if let Some(place) = place {
                filter.push_str(&escaped(values.get(place).copied().unwrap_or_default()));
                rest = &rest[3..];
            } else {
                filter.push('{');
                rest = &rest[1..];
            }
        }
        filter + rest
    }
}

/// `value` as text inside a search filter (RFC 4515).
fn escaped(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for byte in value.chars() {
        match byte {
            '*' | '(' | ')' | '\\' | '\0' => {
                let _ = write!(escaped, "\\{:02x}", u32::from(byte));
            }
            _ => escaped.push(byte),
        }
    }
    escaped
}

/// An entry of the directory: its name and its attributes that are text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entry {
    pub dn: String,
    pub attributes: BTreeMap<String, Vec<String>>,
}

impl Entry {
    /// The values of the attribute `name`, whose letters may be of either case.
    fn values(&self, name: &str) -> &[String] {
        self.attributes
            .iter()
            .find(|(own, _)| own.eq_ignore_ascii_case(name))
            .map_or(&[], |(_, values)| values)
    }

    fn first(&self, name: &str) -> Option<&str> {
        self.values(name).first().map(String::as_str)
    }
}

/// Where users are found.
#[derive(Debug, Clone)]
pub struct Users {
    /// Searched in order.
    pub bases: Vec<Base>,
    /// Whether to search them all, and refuse a name that is in two, instead of taking the first user found.
    pub all: bool,
}

/// A directory whose users sign in with their password there (`authentication_backend`).
#[derive(Debug, Clone)]
pub struct Ldap {
    pub server: Server,
    pub users: Users,
    username_attribute: Option<String>,
    /// The longest attribute that roles can use; none at 0.
    longest: usize,
    allowed: Vec<String>,
}

impl Ldap {
    /// The directory that `config` describes, whose relative paths start in `dir`.
    ///
    /// # Errors
    ///
    /// A setting that is unknown or cannot be used, never with its value.
    pub fn new(config: Map<String, Value>, dir: &Path) -> Result<Self, String> {
        let mut settings = Settings::of_users(config);
        let allowed = settings.list("custom_attr_allowlist")?;
        let old = settings.list("custom_attr_whitelist")?;
        let longest = settings.number("custom_attr_maxval_len")?.unwrap_or(36);
        let made = Self {
            server: settings.server(dir)?,
            users: settings.users()?,
            username_attribute: settings.text("username_attribute")?,
            longest: usize::try_from(longest).unwrap_or(usize::MAX),
            allowed: allowed.or(old).unwrap_or_else(|| vec!["*".to_owned()]),
        };
        settings.finish()?;
        Ok(made)
    }

    /// The user of `entry`, who signed in as `name`.
    #[must_use]
    pub fn user(&self, name: &str, entry: &Entry) -> User {
        let own = self
            .username_attribute
            .as_deref()
            .and_then(|attribute| entry.first(attribute));
        let mut attributes = BTreeMap::from([
            ("ldap.original.username".to_owned(), name.to_owned()),
            ("ldap.dn".to_owned(), entry.dn.clone()),
        ]);
        let allowed = Patterns::new(self.allowed.iter().map(String::as_str));
        for (attribute, values) in &entry.attributes {
            // Never the password, not even its hash.
            if let Some(value) = values.first()
                && (1..=self.longest).contains(&value.chars().count())
                && !attribute.to_ascii_lowercase().contains("password")
                && allowed.matches(attribute)
            {
                attributes.insert(format!("attr.ldap.{attribute}"), value.clone());
            }
        }
        User {
            name: own.unwrap_or(&entry.dn).to_owned(),
            backend_roles: Vec::new(),
            attributes,
            security_roles: Vec::new(),
        }
    }
}

/// A directory that gives users their backend roles (`authorization_backend`).
#[derive(Debug, Clone)]
pub struct Roles {
    pub server: Server,
    pub users: Users,
    /// Where roles are searched, unless only the user's own entry names them.
    pub bases: Vec<Base>,
    /// The attributes of a user that name roles.
    pub named_by: Vec<String>,
    /// The attribute of a user that is `{2}` in a filter.
    passed: Option<String>,
    /// The attribute of a role's entry that is its name; its whole DN when `None`.
    pub name: Option<String>,
    /// How many levels of roles that hold roles are searched; 0 for none.
    pub depth: usize,
    /// Roles whose DN matches are not searched for the roles that hold them.
    ends: Vec<String>,
    skipped: Vec<String>,
    excluded: Vec<String>,
}

impl Roles {
    /// See [`Ldap::new`].
    ///
    /// # Errors
    ///
    /// See [`Ldap::new`].
    pub fn new(config: Map<String, Value>, dir: &Path) -> Result<Self, String> {
        let mut settings = Settings::of_roles(config);
        let bases = settings.bases("roles", "rolebase", ("rolesearch", "(member={0})"))?;
        let is_searched = settings.flag("rolesearch_enabled", true)?;
        let named_by = settings.text("userrolename")?.unwrap_or_default();
        let depth = settings.number("max_nested_depth")?.unwrap_or(30);
        let is_nested = settings.flag("resolve_nested_roles", false)?;
        let name = settings.text("rolename")?;
        let made = Self {
            server: settings.server(dir)?,
            users: settings.users()?,
            bases: if is_searched { bases } else { Vec::new() },
            // `disabled` is what the file that OpenSearch ships says.
            named_by: named_by
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty() && *name != "disabled")
                .map(str::to_owned)
                .collect(),
            depth: if is_nested {
                usize::try_from(depth).unwrap_or(usize::MAX)
            } else {
                0
            },
            name: Some(name.unwrap_or_else(|| "name".to_owned()))
                .filter(|name| !name.eq_ignore_ascii_case("dn")),
            passed: settings.text("userroleattribute")?,
            ends: settings.list("nested_role_filter")?.unwrap_or_default(),
            skipped: settings.list("skip_users")?.unwrap_or_default(),
            excluded: settings.list("exclude_roles")?.unwrap_or_default(),
        };
        settings.finish()?;
        Ok(made)
    }

    /// Whether the directory is not asked for the roles of the user called `name`: its name, or its DN.
    #[must_use]
    pub fn skips(&self, name: &str) -> bool {
        Patterns::new(self.skipped.iter().map(String::as_str)).matches(name)
    }

    /// What stands in the places of a role filter for the user of `entry` called `name`.
    #[must_use]
    pub fn places<'a>(&self, name: &'a str, entry: &'a Entry) -> [&'a str; 3] {
        let passed = self.passed.as_deref();
        let passed = passed.and_then(|attribute| entry.first(attribute));
        [&entry.dn, name, passed.unwrap_or_default()]
    }

    /// What the user's own `entry` names as roles: DNs of roles, and names.
    #[must_use]
    pub fn named(&self, entry: &Entry) -> (Vec<String>, Vec<String>) {
        let values = self.named_by.iter().flat_map(|name| entry.values(name));
        values.cloned().partition(|value| is_dn(value))
    }

    /// Whether the roles that hold the role `dn` are searched.
    #[must_use]
    pub fn goes_on(&self, dn: &str) -> bool {
        !Patterns::new(self.ends.iter().map(String::as_str)).matches(dn)
    }

    /// The names of the roles `found`, and those of `named` that are no DN.
    #[must_use]
    pub fn names(&self, found: &[Entry], named: Vec<String>) -> Vec<String> {
        let own = found.iter().filter_map(|role| match &self.name {
            Some(attribute) => role.first(attribute),
            None => Some(&*role.dn),
        });
        let excluded = Patterns::new(self.excluded.iter().map(String::as_str));
        let all: BTreeSet<String> = own.map(str::to_owned).chain(named).collect();
        all.into_iter()
            .filter(|name| !name.is_empty() && !excluded.matches(name))
            .collect()
    }
}

/// Whether `text` looks like a name in a directory: `cn=admins,dc=example,dc=org`.
fn is_dn(text: &str) -> bool {
    let kind = text.split_once('=').map_or("", |(kind, _)| kind.trim());
    kind.starts_with(|first: char| first.is_ascii_alphanumeric())
        && kind
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '.'))
}

#[cfg(test)]
mod tests;

//! Who may see and change which objects. An object belongs to the tenant it was written in, and a cluster setting can
//! leave it to its writer or to the writer's roles.

use axum::http::{HeaderMap, StatusCode};
use edgewit_security::{Subject, model::SecurityConfig, tenants};

use super::{refused, settings};
use crate::{cluster_settings::Store, error::OpenSearchError};

/// The role whose users see everything.
const ADMIN: &str = "all_access";

/// What a user shares objects by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Filter {
    None,
    User,
    Roles,
    BackendRoles,
}

/// What the cluster settings say.
#[derive(Debug)]
pub(super) struct Rules {
    filter: Filter,
    admins_see_all: bool,
    ignored: Vec<String>,
}

impl Rules {
    pub fn of(settings: &Store) -> Self {
        let filter = match settings.value(settings::FILTER_BY).as_str() {
            "User" => Filter::User,
            "Roles" => Filter::Roles,
            "BackendRoles" => Filter::BackendRoles,
            _ => Filter::None,
        };
        let ignored = settings.value(settings::IGNORED);
        Self {
            filter,
            admins_see_all: settings.value(settings::ADMIN) != "Standard",
            // A list of one can be set as a text.
            ignored: serde_json::from_str(&ignored)
                .unwrap_or_else(|_| ignored.split(',').map(str::to_owned).collect()),
        }
    }
}

/// Who asks, and in which tenant.
#[derive(Debug)]
pub(super) struct Reader<'a> {
    /// None when security is off.
    subject: Option<&'a Subject>,
    pub tenant: String,
    rules: Rules,
}

impl<'a> Reader<'a> {
    /// The one who asks with `headers`.
    ///
    /// # Errors
    ///
    /// 403 for a tenant that the user cannot use, and when the settings share objects by something that the user lacks.
    pub fn new(
        subject: Option<&'a Subject>,
        headers: &HeaderMap,
        rules: Rules,
    ) -> Result<Self, OpenSearchError> {
        let tenant =
            tenants::requested(|name| headers.get(name).and_then(|value| value.to_str().ok()));
        let tenant = tenant.filter(|_| subject.is_some()).unwrap_or_default();
        let reader = Self {
            subject,
            tenant: tenant.to_owned(),
            rules,
        };
        match reader.lacks() {
            Some(reason) => Err(refused(StatusCode::FORBIDDEN, reason)),
            None => Ok(reader),
        }
    }

    /// Why the settings let the user see nothing at all.
    fn lacks(&self) -> Option<&'static str> {
        let has = |tags: Vec<String>| !tags.is_empty();
        match self.rules.filter {
            Filter::User if self.subject.is_none() => {
                Some("Filter-by enabled with security disabled")
            }
            Filter::Roles
                if self
                    .subject
                    .is_none_or(|subject| subject.roles().is_empty()) =>
            {
                Some("User doesn't have roles configured. Contact administrator.")
            }
            Filter::Roles if !has(self.shares()) => {
                Some("No distinguishing roles configured. Contact administrator.")
            }
            Filter::BackendRoles if !has(self.shares()) => {
                Some("User doesn't have backend roles configured. Contact administrator.")
            }
            _ => None,
        }
    }

    /// Checks that the user may use the tenant of the request, to write when `write`.
    ///
    /// # Errors
    ///
    /// 403 when the user may not.
    pub fn permit(&self, config: &SecurityConfig, write: bool) -> Result<(), OpenSearchError> {
        let Some(subject) = self.subject else {
            return Ok(());
        };
        let own = ["", tenants::PRIVATE].contains(&self.tenant.as_str());
        if own || tenants::allows(config, subject, &self.tenant, write) {
            return Ok(());
        }
        let reason = format!("Permission denied for tenant {}", self.tenant);
        Err(refused(StatusCode::FORBIDDEN, reason))
    }

    fn is_admin(&self) -> bool {
        self.subject
            .is_none_or(|subject| subject.roles().contains(ADMIN))
    }

    /// Whether the user may read the names of those who can see an object.
    pub fn sees_access(&self) -> bool {
        self.is_admin()
    }

    /// The names under which the user shares objects by the setting.
    fn shares(&self) -> Vec<String> {
        let Some(subject) = self.subject else {
            return Vec::new();
        };
        let roles = subject.roles().iter();
        match self.rules.filter {
            Filter::None => Vec::new(),
            Filter::User => vec![user(subject)],
            Filter::Roles => roles
                .filter(|role| !self.rules.ignored.contains(role))
                .map(|role| format!("Role:{role}"))
                .collect(),
            Filter::BackendRoles => backend_roles(subject).collect(),
        }
    }

    /// One of these names an object of the tenant must have for the user to see it; any object will do when there is none.
    pub fn needs(&self) -> Vec<String> {
        match self.subject {
            None => Vec::new(),
            Some(subject) if self.tenant == tenants::PRIVATE => vec![user(subject)],
            Some(_) if self.rules.admins_see_all && self.is_admin() => Vec::new(),
            Some(_) => self.shares(),
        }
    }

    /// Whether the user may see the object that belongs to `tenant` and has the names `access`.
    pub fn may_see(&self, tenant: &str, access: &[&str]) -> bool {
        let needs = self.needs();
        self.subject.is_none()
            || self.tenant == tenant
                && (needs.is_empty() || needs.iter().any(|name| access.contains(&name.as_str())))
    }

    /// The names that an object of the user gets: the user, the roles and the backend roles.
    pub fn names(&self) -> Vec<String> {
        let Some(subject) = self.subject else {
            return Vec::new();
        };
        let roles = subject.roles().iter().map(|role| format!("Role:{role}"));
        std::iter::once(user(subject))
            .chain(roles)
            .chain(backend_roles(subject))
            .collect()
    }
}

fn user(subject: &Subject) -> String {
    format!("User:{}", subject.user.name)
}

fn backend_roles(subject: &Subject) -> impl Iterator<Item = String> {
    let roles = subject.user.backend_roles.iter();
    roles.map(|role| format!("BERole:{role}"))
}

#[cfg(test)]
mod tests;

//! Who may use what somebody else made, such as a monitor: users who share backend roles with it (ADR 0451).

use crate::Subject;

/// The role whose users may use everything.
const ADMIN: &str = "all_access";

/// Which backend roles a user needs to use what others made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sharing {
    /// All that it has.
    All,
    /// Those that it has, and no others.
    Exact,
    /// One of those that it has.
    #[default]
    Intersect,
}

impl Sharing {
    /// The names in the settings, in the order OpenSearch lists them.
    pub const NAMES: [&str; 3] = ["all", "exact", "intersect"];

    /// The one with `name`.
    #[must_use]
    pub fn read(name: &str) -> Option<Self> {
        match name {
            "all" => Some(Self::All),
            "exact" => Some(Self::Exact),
            "intersect" => Some(Self::Intersect),
            _ => None,
        }
    }

    /// Whether a user with the backend roles `own` may use what has the backend roles `of`.
    #[must_use]
    pub fn opens(self, own: &[String], of: &[String]) -> bool {
        let has_all = || of.iter().all(|role| own.contains(role));
        match self {
            Self::All => has_all(),
            Self::Exact => has_all() && own.iter().all(|role| of.contains(role)),
            Self::Intersect => of.iter().any(|role| own.contains(role)),
        }
    }
}

/// A user as far as it matters here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub backend_roles: Vec<String>,
    pub is_admin: bool,
}

impl From<&Subject> for Member {
    fn from(subject: &Subject) -> Self {
        Self {
            backend_roles: subject.user.backend_roles.clone(),
            is_admin: subject.roles().contains(ADMIN),
        }
    }
}

/// Why nobody can share something with the backend roles that a request names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    /// It names none, which only an administrator may.
    Nobody,
    /// The user lacks one of them.
    Foreign,
}

impl Member {
    /// The backend roles that something has after this user wrote it. The request may have `asked` for some, and it had
    /// those of `before`. Who changes it can only take away roles of their own.
    ///
    /// # Errors
    ///
    /// The user may not ask for these.
    pub fn sharing_with(
        &self,
        asked: Option<Vec<String>>,
        before: Option<&[String]>,
    ) -> Result<Vec<String>, Unfit> {
        let Some(asked) = asked else {
            return Ok(before.unwrap_or(&self.backend_roles).to_vec());
        };
        if self.is_admin {
            return Ok(asked);
        }
        if asked.is_empty() {
            return Err(Unfit::Nobody);
        }
        if asked.iter().any(|role| !self.backend_roles.contains(role)) {
            return Err(Unfit::Foreign);
        }
        let of_others = before.unwrap_or_default().iter();
        let of_others = of_others.filter(|role| !self.backend_roles.contains(role));
        Ok(of_others.cloned().chain(asked.iter().cloned()).collect())
    }
}

#[cfg(test)]
mod tests;

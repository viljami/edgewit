//! Whose things a user may use, such as monitors or index policies, when a setting keeps those of each team apart
//! (ADR 0451, 0452): a team is the users who share backend roles.

use edgewit_security::teams::{Member, Sharing};

use super::Caller;
use crate::cluster_settings::Store;

/// Who asks, and what the settings let them use.
#[derive(Debug, Clone, Default)]
pub(crate) struct Team {
    pub is_apart: bool,
    pub sharing: Sharing,
    /// None when security is off.
    pub member: Option<Member>,
}

impl Team {
    /// That of `caller`: the setting `filter` keeps the teams apart, and `strategy` says how many backend roles a user
    /// needs to share. One is enough without it.
    pub fn of(
        settings: &Store,
        caller: Option<&Caller>,
        filter: &str,
        strategy: Option<&str>,
    ) -> Self {
        let sharing = strategy.and_then(|name| Sharing::read(&settings.value(name)));
        Self {
            is_apart: settings.is_on(filter),
            sharing: sharing.unwrap_or_default(),
            member: caller.map(|caller| Member::from(caller.0.as_ref())),
        }
    }

    /// The user when there are things that they may not use.
    pub fn outsider(&self) -> Option<&Member> {
        let member = self.member.as_ref()?;
        (self.is_apart && !member.is_admin).then_some(member)
    }

    /// Whether the user has no backend roles, and so no team, although teams are kept apart.
    pub fn is_missing(&self) -> bool {
        let member = self.member.as_ref().filter(|_| self.is_apart);
        member.is_some_and(|member| member.backend_roles.is_empty())
    }

    /// Whether the user may use what belongs to the backend roles `owners`.
    pub fn may_use(&self, owners: &[String]) -> bool {
        self.outsider()
            .is_none_or(|member| self.sharing.opens(&member.backend_roles, owners))
    }

    /// Whether lists show what belongs to `owners`: one shared backend role is enough there.
    pub fn sees(&self, owners: &[String]) -> bool {
        self.outsider()
            .is_none_or(|member| Sharing::Intersect.opens(&member.backend_roles, owners))
    }

    /// The backend roles of the user.
    pub fn backend_roles(&self) -> Option<Vec<String>> {
        let member = self.member.as_ref();
        member.map(|member| member.backend_roles.clone())
    }
}

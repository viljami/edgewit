//! Notification channels that belong to a team (ADR 0452): with
//! `opensearch.notifications.general.filter_by_backend_roles`, a user sees, changes and tests only those of users who
//! share backend roles with them. Whatever sends to a channel, such as a monitor, still may.

use std::convert::Infallible;

use axum::{extract::FromRequestParts, http::request::Parts};
use edgewit_notifications::{
    Refusal,
    channels::{Channels, Entry},
    config::{Body, Config},
    delivery::{Delivery, Status},
};

use crate::{
    security::{Caller, teams::Team},
    state::AppState,
};

/// Whether teams are kept apart.
pub const FILTER: &str = "opensearch.notifications.general.filter_by_backend_roles";
/// Which backend roles a user needs to share.
pub const STRATEGY: &str =
    "opensearch.notifications.general.filter_by_backend_roles_access_strategy";

/// Who asks for channels.
#[derive(Debug, Clone)]
pub struct Keeper(Team);

impl FromRequestParts<AppState> for Keeper {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Infallible> {
        let settings = &state.node.settings;
        let caller = parts.extensions.get::<Caller>();
        Ok(Self(Team::of(settings, caller, FILTER, Some(STRATEGY))))
    }
}

impl Keeper {
    /// Refuses a user without a team.
    ///
    /// # Errors
    ///
    /// 403.
    pub fn check(&self) -> Result<(), Refusal> {
        if self.0.is_missing() {
            let reason = "User doesn't have backend roles configured. Contact administrator.";
            return Err(Refusal::status(403, reason));
        }
        Ok(())
    }

    /// The backend roles that something of this user belongs to.
    #[must_use]
    pub fn access(&self) -> Vec<String> {
        self.0.backend_roles().unwrap_or_default()
    }

    /// Whether the user may use `entry`. What belongs to no backend role is everybody's.
    fn may_use(&self, entry: &Entry) -> bool {
        entry.access.is_empty() || self.0.may_use(&entry.access)
    }

    /// Refuses the use of `ids` when one of them belongs to another team. One that is not there is for the caller to
    /// refuse.
    ///
    /// # Errors
    ///
    /// 403.
    pub fn check_use<'a>(
        &self,
        channels: &Channels,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), Refusal> {
        for id in ids {
            let Some(entry) = channels.get(id) else {
                return Ok(());
            };
            if !self.may_use(entry) {
                let reason = format!("Permission denied for NotificationConfig {id}");
                return Err(Refusal::status(403, reason));
            }
        }
        Ok(())
    }

    /// Refuses a mail channel whose server or addresses belong to another team.
    ///
    /// # Errors
    ///
    /// 403.
    pub fn check_mail(&self, channels: &Channels, config: &Config) -> Result<(), Refusal> {
        let Body::Email(email) = &config.body else {
            return Ok(());
        };
        let named = std::iter::once(&email.account).chain(&email.groups);
        self.check_use(channels, named.map(String::as_str))
    }

    /// Leaves in `channels` what lists show to this user.
    pub fn narrow(&self, channels: &mut Channels) {
        channels.retain(|entry| entry.access.is_empty() || self.0.sees(&entry.access));
    }

    /// How the test of the channel `id` ends when it belongs to another team.
    #[must_use]
    pub fn refused(&self, channels: &Channels, id: &str) -> Option<Delivery> {
        self.check_use(channels, [id]).err()?;
        let status = Status::new(403, format!("Access denied for channel {id}"));
        Some(Delivery {
            name: "invalid-access".to_owned(),
            ..Delivery::new(id, None, status)
        })
    }
}

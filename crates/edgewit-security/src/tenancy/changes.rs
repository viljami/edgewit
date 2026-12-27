//! What the REST API changed of the Dashboards settings (ADR 0421). It holds only what was set there, so that everything else
//! still follows `security.dashboards.*`.

use serde::{Deserialize, Serialize};

use super::Dashboards;

/// A way to sign in that Dashboards offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum SignIn {
    Basic,
    Saml,
    Openid,
    Anonymous,
}

impl SignIn {
    const ALL: [Self; 4] = [Self::Basic, Self::Saml, Self::Openid, Self::Anonymous];

    /// The one called `name`, in letters of any case.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|option| option.kind().eq_ignore_ascii_case(name))
    }

    /// The `http_authenticator.type` of the domains that sign in this way.
    #[must_use]
    pub fn kind(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Saml => "saml",
            Self::Openid => "openid",
            Self::Anonymous => "anonymous",
        }
    }
}

/// The stored file, and the body of `PUT api/tenancy/config`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Changes {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multitenancy_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub private_tenant_enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_tenant: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sign_in_options: Option<Vec<SignIn>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preferred_tenants: Option<Vec<String>>,
}

impl Changes {
    /// These, and what `earlier` ones say about the rest.
    #[must_use]
    pub fn or(self, earlier: &Self) -> Self {
        let earlier = earlier.clone();
        Self {
            multitenancy_enabled: self.multitenancy_enabled.or(earlier.multitenancy_enabled),
            private_tenant_enabled: self
                .private_tenant_enabled
                .or(earlier.private_tenant_enabled),
            default_tenant: self.default_tenant.or(earlier.default_tenant),
            sign_in_options: self.sign_in_options.or(earlier.sign_in_options),
            preferred_tenants: self.preferred_tenants.or(earlier.preferred_tenants),
        }
    }

    /// `settings` with these changes.
    #[must_use]
    pub fn over(&self, settings: &Dashboards) -> Dashboards {
        let changes = self.clone();
        let settings = settings.clone();
        Dashboards {
            multitenancy_enabled: changes
                .multitenancy_enabled
                .unwrap_or(settings.multitenancy_enabled),
            private_tenant_enabled: changes
                .private_tenant_enabled
                .unwrap_or(settings.private_tenant_enabled),
            default_tenant: changes.default_tenant.unwrap_or(settings.default_tenant),
            sign_in_options: changes.sign_in_options.unwrap_or(settings.sign_in_options),
            preferred_tenants: changes
                .preferred_tenants
                .unwrap_or(settings.preferred_tenants),
            ..settings
        }
    }
}

/// Reads the changes from JSON, as the stored file holds them.
///
/// # Errors
///
/// An unknown field, or a field of the wrong type.
pub fn from_value(value: serde_json::Value) -> Result<Changes, String> {
    serde_json::from_value(value).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests;

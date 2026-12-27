//! `/_plugins/_security/api/tenancy/config` (`MultiTenancyConfigApiAction`, ADR 0421): the Dashboards settings that `GET`
//! shows and `PUT` changes. A `PUT` leaves what it does not name as it is.

use serde_json::{Map, Value, json};

use super::{BLANK_ITEM, Reply};
use crate::{
    model::SecurityConfig,
    tenancy::{
        Dashboards,
        changes::{Changes, SignIn},
    },
};

/// The names of the global tenant, in lowercase, that need no tenant to exist.
const GLOBAL: [&str; 2] = ["", "global"];

/// The name of the private tenant, in lowercase.
const PRIVATE: &str = "private";

/// The plugin's limits.
const MAX_LENGTH: usize = 256;
const MAX_PREFERRED: usize = 100;

const NOT_A_BOOLEAN: &str = "Boolean expected";
const NOT_A_TEXT: &str = "String expected";
const NOT_A_LIST: &str = "Array expected";

/// What the settings may name.
#[derive(Clone, Copy)]
pub struct Known<'a> {
    pub config: &'a SecurityConfig,
    /// How users sign in, as `GET api/securityconfig` shows it.
    pub sign_in: &'a Value,
}

/// `GET /api/tenancy/config`.
#[must_use]
pub fn get(settings: &Dashboards) -> Reply {
    Reply {
        status: 200,
        body: json!({
            "default_tenant": settings.default_tenant,
            "private_tenant_enabled": settings.private_tenant_enabled,
            "multitenancy_enabled": settings.multitenancy_enabled,
            "sign_in_options": settings.sign_in_options,
            "preferred_tenants": settings.preferred_tenants,
        }),
    }
}

/// `PUT /api/tenancy/config`: the changes that `body` asks for.
///
/// # Errors
///
/// The plugin's 400s for an empty body, unknown keys, wrong types, and a way to sign in that no domain has.
pub fn put(body: &Value, known: Known<'_>) -> Result<Changes, Reply> {
    let names = [
        "default_tenant",
        "private_tenant_enabled",
        "multitenancy_enabled",
        "sign_in_options",
        "preferred_tenants",
    ];
    let content = super::fields(body, &names)?;
    let mut wrong = Map::new();
    let changes = Changes {
        default_tenant: read(content, &mut wrong, "default_tenant", tenant),
        private_tenant_enabled: read(content, &mut wrong, "private_tenant_enabled", boolean),
        multitenancy_enabled: read(content, &mut wrong, "multitenancy_enabled", boolean),
        sign_in_options: None,
        preferred_tenants: read(content, &mut wrong, "preferred_tenants", preferred),
    };
    let options = read(content, &mut wrong, "sign_in_options", |options| {
        options.as_array().ok_or_else(|| NOT_A_LIST.to_owned())
    });
    if !wrong.is_empty() {
        let mut refused = Reply::error("Wrong datatype");
        for (name, why) in wrong {
            refused.body[name] = why;
        }
        return Err(refused);
    }
    let options = options.map_or(&[][..], Vec::as_slice);
    let tenants = changes.preferred_tenants.iter().flatten();
    if options.iter().any(super::is_blank) || tenants.clone().any(|name| name.trim().is_empty()) {
        return Err(Reply::error(BLANK_ITEM));
    }
    let options: Vec<SignIn> = options
        .iter()
        .map(|option| offered(option, known.sign_in))
        .collect::<Result<_, _>>()?;
    Ok(Changes {
        // An empty list keeps the options as they are.
        sign_in_options: Some(options).filter(|options| !options.is_empty()),
        ..changes
    })
}

/// Checks that Dashboards can start with `settings`.
///
/// # Errors
///
/// A private tenant that is off and still the default one, or a default tenant that does not exist.
pub fn check(settings: &Dashboards, known: Known<'_>) -> Result<(), Reply> {
    let name = settings.default_tenant.to_lowercase();
    if name == PRIVATE {
        return if settings.private_tenant_enabled {
            Ok(())
        } else {
            Err(illegal(
                "Private tenant can not be disabled if it is the default tenant.",
            ))
        };
    }
    let mut tenants = known.config.tenants.keys();
    if GLOBAL.contains(&name.as_str()) || tenants.any(|tenant| tenant.to_lowercase() == name) {
        return Ok(());
    }
    Err(illegal(&format!(
        "{} can not be set to default tenant. Default tenant should be selected from one of the available tenants.",
        settings.default_tenant
    )))
}

/// The field `name` of `content` as `parse` reads it, or why it cannot in `wrong`.
fn read<'a, T>(
    content: &'a Map<String, Value>,
    wrong: &mut Map<String, Value>,
    name: &str,
    parse: impl Fn(&'a Value) -> Result<T, String>,
) -> Option<T> {
    parse(content.get(name)?)
        .map_err(|why| wrong.insert(name.to_owned(), why.into()))
        .ok()
}

fn boolean(value: &Value) -> Result<bool, String> {
    super::boolean(value).ok_or_else(|| NOT_A_BOOLEAN.to_owned())
}

fn tenant(value: &Value) -> Result<String, String> {
    let name = value.as_str().ok_or(NOT_A_TEXT)?;
    if name.trim().is_empty() {
        return Err("default_tenant must not be null or empty".to_owned());
    }
    let length = name.chars().count();
    if length > MAX_LENGTH {
        return Err(format!(
            "default_tenant length [{length}] exceeds max [{MAX_LENGTH}]"
        ));
    }
    let is_safe = |c: char| c.is_ascii_alphanumeric() || "_:-".contains(c);
    if name != "*" && !name.chars().all(is_safe) {
        return Err(
            "default_tenant contains invalid characters; allowed: A-Z a-z 0-9 _ - :".to_owned(),
        );
    }
    Ok(name.to_owned())
}

fn preferred(value: &Value) -> Result<Vec<String>, String> {
    let items = value.as_array().ok_or(NOT_A_LIST)?;
    if items.len() > MAX_PREFERRED {
        return Err(format!(
            "Array field [preferred_tenants] exceeds maximum size of {MAX_PREFERRED}"
        ));
    }
    let names = items.iter().map(|item| item.as_str().map(str::to_owned));
    names
        .collect::<Option<_>>()
        .ok_or_else(|| "preferred_tenants should only contain string values.".to_owned())
}

/// The way to sign in that `option` names, if a domain of `sign_in` has it. Whether anyone may come in without a name is
/// not checked, as in the plugin.
fn offered(option: &Value, sign_in: &Value) -> Result<SignIn, Reply> {
    let text = option
        .as_str()
        .map_or_else(|| option.to_string(), str::to_owned);
    let Some(option) = SignIn::named(&text) else {
        return Err(illegal(&format!(
            "Validation failure: {text} is not a recognized sign-in option."
        )));
    };
    let mut domains = sign_in["authc"].as_object().into_iter().flatten();
    let is_on = domains.any(|(_, domain)| {
        let kind = domain["http_authenticator"]["type"].as_str();
        domain["http_enabled"] == true
            && kind.is_some_and(|kind| kind.eq_ignore_ascii_case(option.kind()))
    });
    if is_on || option == SignIn::Anonymous {
        return Ok(option);
    }
    Err(illegal(&format!(
        "Validation failure: {} authentication provider is not available for this cluster.",
        option.kind().to_uppercase()
    )))
}

/// OpenSearch's 400 for an argument it does not take.
fn illegal(reason: &str) -> Reply {
    let cause = json!({"type": "illegal_argument_exception", "reason": reason});
    Reply {
        status: 400,
        body: json!({
            "error": {
                "root_cause": [cause],
                "type": "illegal_argument_exception",
                "reason": reason,
            },
            "status": 400,
        }),
    }
}

#[cfg(test)]
mod tests;

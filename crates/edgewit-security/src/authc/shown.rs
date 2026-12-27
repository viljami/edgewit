//! `config.yml` as `GET /_plugins/_security/api/securityconfig` shows it (ADR 0364): the sections Edgewit reads, with
//! OpenSearch's defaults for what they leave out, and without secrets.

use serde_json::{Map, Value, json};

use super::proxy::PROXIES;

/// What stands in for a secret.
pub const HIDDEN: &str = "**********";

/// The settings of a domain or a role source that OpenSearch knows.
const NAMES: &[&str] = &[
    "http_enabled",
    "order",
    "description",
    "http_authenticator",
    "authentication_backend",
    "authorization_backend",
];

/// What is shown without a file: HTTP Basic with internal users.
pub(super) fn without_file() -> Value {
    let basic = json!({"authc": {super::INTERNAL: {"http_authenticator": {"type": "basic"}}}});
    dynamic(basic.as_object())
}

/// `config.dynamic` of the file, shown.
pub(super) fn dynamic(file: Option<&Map<String, Value>>) -> Value {
    let of_file = |name: &str| file.and_then(|file| file.get(name));
    let section = |name: &str| of_file(name).and_then(Value::as_object);
    let on = |name: &str| of_file(name) == Some(&Value::Bool(true));
    let http = section("http");
    let mut xff =
        json!({"enabled": false, "internalProxies": PROXIES, "remoteIpHeader": "X-Forwarded-For"});
    let own = http.and_then(|http| http.get("xff"));
    merge(&mut xff, own.and_then(Value::as_object));
    let anonymous = http.and_then(|http| http.get("anonymous_auth_enabled"));
    let mut on_behalf = json!({"enabled": false});
    merge(&mut on_behalf, section("on_behalf_of"));
    hide(&mut on_behalf);
    json!({
        "http": {"anonymous_auth_enabled": anonymous.unwrap_or(&Value::Bool(false)), "xff": xff},
        "authc": domains(section("authc"), &json!({
            "http_enabled": true,
            "order": 0,
            "http_authenticator": {"challenge": true, "config": {}},
            "authentication_backend": {"type": "intern", "config": {}},
        })),
        "authz": domains(section("authz"), &json!({
            "http_enabled": true,
            "authorization_backend": {"type": "noop", "config": {}},
        })),
        "auth_failure_listeners": {},
        "disable_rest_auth": false,
        "disable_intertransport_auth": false,
        "do_not_fail_on_forbidden": on("do_not_fail_on_forbidden"),
        "do_not_fail_on_forbidden_empty": on("do_not_fail_on_forbidden_empty"),
        "filtered_alias_mode": "warn",
        "hosts_resolver_mode": "ip-only",
        "multi_rolespan_enabled": true,
        "on_behalf_of": on_behalf,
        "privileges_evaluation_ignore_unauthorized_indices": true,
        "respect_request_indices_options": false,
    })
}

/// The domains `file`, each over `defaults`.
fn domains(file: Option<&Map<String, Value>>, defaults: &Value) -> Value {
    let shown = file.into_iter().flatten().map(|(name, domain)| {
        let mut shown = defaults.clone();
        let mut domain = domain.as_object().cloned().unwrap_or_default();
        domain.retain(|name, _| NAMES.contains(&name.as_str()));
        merge(&mut shown, Some(&domain));
        hide(&mut shown);
        (name.clone(), shown)
    });
    Value::Object(shown.collect())
}

/// Puts what `own` says over `defaults`, section by section. `null` leaves a default as it is.
fn merge(defaults: &mut Value, own: Option<&Map<String, Value>>) {
    for (name, value) in own.into_iter().flatten().filter(|(_, own)| !own.is_null()) {
        match value.as_object() {
            Some(section) if defaults[name].is_object() => {
                merge(&mut defaults[name], Some(section));
            }
            _ => defaults[name] = value.clone(),
        }
    }
}

/// Whether `value` holds nothing but what `shown` has.
#[must_use]
pub fn is_within(value: &Value, shown: &Value) -> bool {
    match (value, shown) {
        (Value::Object(settings), Value::Object(shown)) => settings.iter().all(|(name, value)| {
            let shown = shown.get(name);
            shown.is_some_and(|shown| is_within(value, shown))
        }),
        _ => value == shown,
    }
}

/// Replaces every secret in `value`.
fn hide(value: &mut Value) {
    match value {
        Value::Object(settings) => {
            for (name, value) in settings {
                if is_secret(name) {
                    *value = HIDDEN.into();
                } else {
                    hide(value);
                }
            }
        }
        Value::Array(values) => values.iter_mut().for_each(hide),
        _ => {}
    }
}

/// Whether the setting `name` holds a secret itself, and not the name of a file that does.
fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let holds = [
        "password",
        "secret",
        "signing_key",
        "encryption_key",
        "exchange_key",
        "private_key",
        "pemkey_content",
    ];
    !name.ends_with("filepath") && holds.iter().any(|secret| name.contains(secret))
}

#[cfg(test)]
mod tests;

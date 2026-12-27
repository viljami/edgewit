//! `api/tenancy/config`. The texts are those OpenSearch 3.10.1 answers, but where a comment says otherwise.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Known, check, get, put};
use crate::{SecurityConfig, model::Tenant, rest::Reply, tenancy::Dashboards};

fn with_known<T>(run: impl FnOnce(Known<'_>) -> T) -> T {
    let mut config = SecurityConfig::default();
    config
        .tenants
        .insert("Finance".to_owned(), Tenant::default());
    let domain =
        |kind: &str, on: bool| json!({"http_enabled": on, "http_authenticator": {"type": kind}});
    let sign_in = json!({"authc": {
        "users": domain("basic", true),
        "provider": domain("OpenID", true),
        "service": domain("saml", false),
        "tokens": domain("jwt", true),
    }});
    run(Known {
        config: &config,
        sign_in: &sign_in,
    })
}

/// What `body` makes of the shipped settings, as `GET` shows it.
fn changed(body: &Value) -> Result<Value, Reply> {
    with_known(|known| {
        let settings = put(body, known)?.over(&Dashboards::default());
        check(&settings, known)?;
        Ok(get(&settings).body)
    })
}

fn shown(other: &Value) -> Value {
    let mut shown = json!({
        "default_tenant": "",
        "private_tenant_enabled": true,
        "multitenancy_enabled": true,
        "sign_in_options": [],
        "preferred_tenants": [],
    });
    for (name, value) in other.as_object().expect("fields") {
        shown[name] = value.clone();
    }
    shown
}

#[rstest]
#[case::off(json!({"multitenancy_enabled": false}))]
#[case::no_private(json!({"private_tenant_enabled": false}))]
#[case::the_global_tenant(json!({"default_tenant": "Global"}))]
#[case::the_private_tenant(json!({"default_tenant": "Private"}))]
#[case::a_tenant(json!({"default_tenant": "Finance"}))]
#[case::a_tenant_in_small_letters(json!({"default_tenant": "finance"}))]
#[case::any_preferred(json!({"preferred_tenants": ["finance", "not there"]}))]
#[case::the_most_preferred(json!({"preferred_tenants": vec!["a"; 100]}))]
#[case::basic_and_a_provider(json!({"sign_in_options": ["OPENID", "BASIC"]}))]
#[case::without_a_name(json!({"sign_in_options": ["ANONYMOUS"]}))]
#[case::none(json!({"sign_in_options": []}))]
fn a_put_changes_what_it_names(#[case] body: Value) {
    assert_eq!(changed(&body), Ok(shown(&body)));
}

#[rstest]
#[case(json!({"sign_in_options": ["basic", "openid"]}), json!({"sign_in_options": ["BASIC", "OPENID"]}))]
#[case(json!({"private_tenant_enabled": "false"}), json!({"private_tenant_enabled": false}))]
fn names_and_texts_are_read(#[case] body: Value, #[case] expected: Value) {
    assert_eq!(changed(&body), Ok(shown(&expected)));
}

#[rstest]
#[case::nothing(json!({}), json!({"reason": "Request body required for this action."}))]
#[case::an_empty_list(json!([]), json!({"reason": "Request body required for this action."}))]
#[case::a_text(json!("x"), json!({"reason": "Could not parse content of request."}))]
#[case::unknown(
    json!({"foo": 1, "multitenancy_enabled": 3}),
    json!({"reason": "Invalid configuration", "invalid_keys": {"keys": "foo"}})
)]
#[case::several(
    json!({
        "private_tenant_enabled": null,
        "preferred_tenants": null,
        "multitenancy_enabled": "no",
        "default_tenant": "a b",
        "sign_in_options": "BASIC",
    }),
    json!({
        "reason": "Wrong datatype",
        "multitenancy_enabled": "Boolean expected",
        "private_tenant_enabled": "Boolean expected",
        "default_tenant": "default_tenant contains invalid characters; allowed: A-Z a-z 0-9 _ - :",
        "preferred_tenants": "Array expected",
        "sign_in_options": "Array expected",
    })
)]
#[case::no_text(
    json!({"default_tenant": null}),
    json!({"reason": "Wrong datatype", "default_tenant": "String expected"})
)]
#[case::an_empty_name(
    json!({"default_tenant": ""}),
    json!({"reason": "Wrong datatype", "default_tenant": "default_tenant must not be null or empty"})
)]
#[case::a_long_name(
    json!({"default_tenant": "a".repeat(257)}),
    json!({"reason": "Wrong datatype", "default_tenant": "default_tenant length [257] exceeds max [256]"})
)]
#[case::too_many(
    json!({"preferred_tenants": vec!["a"; 101]}),
    json!({
        "reason": "Wrong datatype",
        "preferred_tenants": "Array field [preferred_tenants] exceeds maximum size of 100",
    })
)]
#[case::a_number(
    json!({"preferred_tenants": ["a", 1]}),
    json!({
        "reason": "Wrong datatype",
        "preferred_tenants": "preferred_tenants should only contain string values.",
    })
)]
#[case::a_blank_tenant(
    json!({"preferred_tenants": ["a", " "]}),
    json!({"reason": "`null` or blank values are not allowed as json array elements"})
)]
#[case::a_blank_option(
    json!({"sign_in_options": [null]}),
    json!({"reason": "`null` or blank values are not allowed as json array elements"})
)]
fn content_is_checked(#[case] body: Value, #[case] why: Value) {
    let mut expected = why;
    expected["status"] = "error".into();
    let reply = changed(&body).expect_err("a refusal");
    assert_eq!((reply.status, reply.body), (400, expected));
}

#[rstest]
#[case(
    json!({"default_tenant": "global_tenant"}),
    "global_tenant can not be set to default tenant. Default tenant should be selected from one of the available tenants."
)]
#[case::the_longest_name(
    json!({"default_tenant": "a".repeat(256)}),
    &format!("{} can not be set to default tenant. Default tenant should be selected from one of the available tenants.", "a".repeat(256))
)]
#[case(
    json!({"default_tenant": "*"}),
    "* can not be set to default tenant. Default tenant should be selected from one of the available tenants."
)]
#[case(
    json!({"default_tenant": "private", "private_tenant_enabled": false}),
    "Private tenant can not be disabled if it is the default tenant."
)]
#[case(
    json!({"sign_in_options": ["jwt"]}),
    "Validation failure: jwt is not a recognized sign-in option."
)]
#[case(
    json!({"sign_in_options": [1]}),
    "Validation failure: 1 is not a recognized sign-in option."
)]
#[case(
    json!({"sign_in_options": ["basic", "saml"]}),
    "Validation failure: SAML authentication provider is not available for this cluster."
)]
fn what_does_not_exist_is_refused(#[case] body: Value, #[case] why: &str) {
    let reply = changed(&body).expect_err("a refusal");
    let cause = json!({"type": "illegal_argument_exception", "reason": why});
    let mut error = cause.clone();
    error["root_cause"] = json!([cause]);
    assert_eq!(reply.status, 400);
    assert_eq!(reply.body, json!({"error": error, "status": 400}));
}

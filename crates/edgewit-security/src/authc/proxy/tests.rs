//! The expected answers are those of OpenSearch 3.10.1 with the same settings and headers.

use rstest::rstest;
use serde_json::json;

use super::*;

fn xff(settings: &Value) -> Xff {
    Xff::new(settings.as_object().cloned().unwrap_or_default()).expect("settings")
}

fn ip(text: &str) -> IpAddr {
    text.parse().expect("an address")
}

#[rstest]
#[case::the_client(&["1.2.3.4"], "1.2.3.4")]
#[case::through_two_proxies(&["1.2.3.4, 10.0.0.1"], "1.2.3.4")]
#[case::what_a_client_claims(&["1.2.3.4 ,9.9.9.9"], "9.9.9.9")]
#[case::only_proxies(&["10.0.0.1,10.0.0.1"], "10.0.0.1")]
#[case::two_headers(&["1.1.1.1", "2.2.2.2"], "2.2.2.2")]
#[case::another_family(&["::1"], "::1")]
fn a_proxy_names_the_client(#[case] forwarded: &[&str], #[case] expected: &str) {
    let xff = xff(&json!({"enabled": true, "internalProxies": r"172\.17\.0\.1|10\.0\.0\.1"}));
    assert_eq!(xff.header, "x-forwarded-for");
    let client = xff.client(ip("172.17.0.1"), forwarded.iter().copied());
    assert_eq!(client, Ok(Some(ip(expected))));
}

#[test]
fn only_a_proxy_names_the_client() {
    let xff = xff(&json!({"internalProxies": r"10\.0\.0\.1", "remoteIpHeader": "X-Real"}));
    assert_eq!(xff.header, "x-real");
    let client = |peer: &str, forwarded: &[&str]| xff.client(ip(peer), forwarded.iter().copied());
    assert_eq!(client("10.0.0.2", &["1.2.3.4"]), Ok(None));
    assert_eq!(client("10.0.0.2", &["no address"]), Ok(None));
    // The whole address must match.
    assert_eq!(client("10.0.0.10", &["1.2.3.4"]), Ok(None));
    assert_eq!(client("10.0.0.1", &[]), Ok(None));
    assert_eq!(client("10.0.0.1", &[""]), Ok(None));
    assert_eq!(
        client("::ffff:10.0.0.1", &["1.2.3.4"]),
        Ok(Some(ip("1.2.3.4")))
    );
    assert_eq!(
        client("10.0.0.1", &["foo, 10.0.0.1"]),
        Err("Cannot resolve address foo".to_owned())
    );
}

/// Java writes an IPv6 address without `::`, and so do the patterns made for it.
#[rstest]
#[case::java("0:0:0:0:0:0:0:1")]
#[case::short("::1")]
fn a_proxy_may_have_an_ipv6_address(#[case] pattern: &str) {
    let xff = xff(&json!({"internalProxies": pattern}));
    let client = xff.client(ip("::1"), ["1.2.3.4"].into_iter());
    assert_eq!(client, Ok(Some(ip("1.2.3.4"))));
}

#[rstest]
#[case("10.1.2.3", true)]
#[case("192.168.1.1", true)]
#[case("169.254.0.1", true)]
#[case("127.0.0.1", true)]
#[case("172.16.0.1", true)]
#[case("172.29.0.1", true)]
#[case("172.31.0.1", true)]
#[case("172.32.0.1", false)]
#[case("8.8.8.8", false)]
fn private_addresses_are_proxies_by_default(#[case] peer: &str, #[case] is_proxy: bool) {
    let client = xff(&json!({})).client(ip(peer), ["1.2.3.4"].into_iter());
    assert_eq!(client, Ok(is_proxy.then(|| ip("1.2.3.4"))));
}

#[rstest]
#[case(json!({"internalProxies": "("}), "http.xff.internalProxies: ")]
#[case(json!({"proxiesHeader": "x"}), "http.xff: unknown field `proxiesHeader`")]
fn wrong_settings_of_the_address_are_refused(#[case] settings: Value, #[case] why: &str) {
    let settings = settings.as_object().cloned().expect("settings");
    let refusal = Xff::new(settings).expect_err("refused");
    assert!(refusal.starts_with(why), "{refusal}");
}

fn proxy(is_extended: bool, settings: &Value) -> Proxy {
    let settings = settings.as_object().cloned().expect("settings");
    Proxy::new(is_extended, settings).expect("settings")
}

type Headers = &'static [(&'static str, &'static str)];

#[rstest]
#[case::alone(&[("x-user", "ann lee")], "ann lee", &[])]
#[case::roles(&[("x-user", "ann"), ("x-roles", "a, b,,c ,a")], "ann", &["a", "b", "c"])]
#[case::the_last_counts(&[("x-user", "a"), ("x-roles", "a"), ("x-user", "b"), ("x-roles", "b")], "b", &["b"])]
fn the_headers_name_the_user(#[case] headers: Headers, #[case] name: &str, #[case] roles: &[&str]) {
    let settings = json!({"user_header": "X-User", "roles_header": "X-Roles"});
    let user = proxy(false, &settings).user(headers).expect("a user");
    assert_eq!(user.name, name);
    assert_eq!(user.backend_roles, roles);
    assert!(user.attributes.is_empty());
}

#[rstest]
#[case::nothing(&[("x-roles", "a")])]
#[case::empty(&[("x-user", "")])]
fn without_a_name_there_is_no_user(#[case] headers: Headers) {
    let settings = json!({"user_header": "x-user", "roles_header": "x-roles"});
    assert_eq!(proxy(false, &settings).user(headers), None);
}

#[test]
fn the_roles_have_the_separator_of_the_settings() {
    let settings = json!({"user_header": "u", "roles_header": "r", "roles_separator": "[;|]"});
    let user = proxy(false, &settings).user(&[("u", "ann"), ("r", "a,b;c|d")]);
    assert_eq!(user.expect("a user").backend_roles, ["a,b", "c", "d"]);
}

#[test]
fn an_extended_proxy_gives_attributes() {
    let headers: Headers = &[
        ("x-user", "ann"),
        ("x-ext-dept", "x"),
        ("x-ext-dept", "y"),
        ("x-ext-team", "a,b"),
        ("x-other", "z"),
    ];
    let settings = json!({"user_header": "x-user", "attr_header_prefix": "X-Ext-"});
    let user = proxy(true, &settings).user(headers).expect("a user");
    let attributes: Vec<_> = user.named_attributes().collect();
    let expected = [
        ("attr.proxy.dept".to_owned(), "x,y"),
        ("attr.proxy.team".to_owned(), "a,b"),
        ("attr.proxy.username".to_owned(), "ann"),
    ];
    assert_eq!(attributes, expected);

    for prefix in [json!(null), json!("")] {
        let settings = json!({"user_header": "x-user", "attr_header_prefix": prefix});
        let user = proxy(true, &settings).user(headers).expect("a user");
        assert!(user.attributes.is_empty());
    }
}

#[test]
fn a_proxy_knows_its_headers() {
    let settings =
        json!({"user_header": "X-User", "roles_header": "X-Roles", "attr_header_prefix": "X-Ext-"});
    let proxy = proxy(true, &settings);
    for name in ["x-user", "x-roles", "x-ext-dept"] {
        assert!(proxy.reads(name), "{name}");
    }
    assert!(!proxy.reads("x-other"));
}

#[rstest]
#[case(json!({}), "user_header is missing")]
#[case(json!({"user_header": ""}), "user_header is missing")]
#[case(json!({"user_header": "u", "roles_separator": "("}), "roles_separator: ")]
#[case(json!({"user_header": "u", "attr_header_prefix": "x"}), "attr_header_prefix needs the type extended-proxy")]
#[case(json!({"user_header": "u", "other": 1}), "unknown field `other`")]
fn wrong_settings_are_refused(#[case] settings: Value, #[case] why: &str) {
    let settings = settings.as_object().cloned().expect("settings");
    let refusal = Proxy::new(false, settings).expect_err("refused");
    assert!(refusal.starts_with(why), "{refusal}");
}

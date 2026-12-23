use rstest::rstest;
use serde_json::json;

use super::*;

fn users(config: Value) -> Result<Ldap, String> {
    Ldap::new(object(config), Path::new("/config"))
}

fn roles(config: Value) -> Roles {
    Roles::new(object(config), Path::new("/config")).expect("roles")
}

fn object(config: Value) -> Map<String, Value> {
    match config {
        Value::Object(config) => config,
        _ => panic!("an object"),
    }
}

fn entry(dn: &str, attributes: &[(&str, &[&str])]) -> Entry {
    let texts = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect();
    Entry {
        dn: dn.to_owned(),
        attributes: attributes
            .iter()
            .map(|(name, values)| ((*name).to_owned(), texts(values)))
            .collect(),
    }
}

fn ann() -> Entry {
    entry(
        "cn=Ann Smith,ou=people,dc=example,dc=org",
        &[
            ("uid", &["ann"]),
            ("mail", &["ann@example.org", "ann2@example.org"]),
            ("userPassword", &["changeme"]),
            ("description", &["a text of thirty-seven letters in all"]),
            ("title", &["a text of thirty-six letters, as max"]),
            ("empty", &[""]),
            ("none", &[]),
        ],
    )
}

#[test]
fn settings_have_opensearchs_defaults() {
    let ldap = users(json!({})).expect("a directory");
    assert_eq!(ldap.server.urls, ["ldap://localhost"]);
    assert_eq!(ldap.server.bind, None);
    assert_eq!(ldap.server.connect_timeout, Duration::from_secs(5));
    assert_eq!(ldap.server.response_timeout, None);
    let endless = users(json!({"response_timeout": 0})).expect("a directory");
    assert_eq!(endless.server.response_timeout, None);
    assert!(!ldap.server.tls.enable_ssl && !ldap.server.start_tls && !ldap.users.all);
    let place = |filter: &str| Base {
        base: String::new(),
        filter: filter.to_owned(),
    };
    assert_eq!(ldap.users.bases, [place("(sAMAccountName={0})")]);

    let roles = roles(json!({"userrolename": "disabled"}));
    assert_eq!(roles.bases, [place("(member={0})")]);
    assert_eq!(roles.name.as_deref(), Some("name"));
    assert_eq!((roles.depth, roles.named_by.len()), (0, 0));
}

/// What both backends of OpenSearch's example have, and settings that say how the plugin works inside.
#[test]
fn settings_are_read() {
    let config = json!({
        "hosts": ["one:636", "two"],
        "enable_ssl": true,
        "enable_start_tls": false,
        "enable_ssl_client_auth": false,
        "verify_hostnames": false,
        "pemtrustedcas_filepath": "ca.pem",
        "pemcert_filepath": "cert.pem",
        "pemkey_filepath": "/key.pem",
        "bind_dn": "cn=reader",
        "password": 12345,
        "connect_timeout": 100,
        "response_timeout": 200,
        "userbase": "ou=people",
        "usersearch": "(uid={0})",
        "username_attribute": null,
        "users": {"b": {"base": "ou=b", "order": 2}, "a": {"base": "ou=a", "search": "(cn={0})", "order": 1}},
        "search_all_bases": true,
        "rolebase": "ou=groups",
        "rolename": "DN",
        "userrolename": "memberOf, ou",
        "resolve_nested_roles": true,
        "max_nested_depth": 3,
        "pool.enabled": false,
        "pool": {"enabled": false},
        "connection_strategy": "active_passive",
    });
    let ldap = users(config.clone()).expect("a directory");
    let server = &ldap.server;
    assert_eq!(server.urls, ["ldaps://one:636", "ldaps://two"]);
    let bind = ("cn=reader".to_owned(), "12345".to_owned());
    assert_eq!(server.bind, Some(bind));
    assert_eq!(server.connect_timeout, Duration::from_millis(100));
    assert_eq!(server.response_timeout, Some(Duration::from_millis(200)));
    let shown = format!("{server:?}");
    assert!(shown.contains(&server.urls[0]), "{shown}");
    assert!(!shown.contains("12345"), "{shown}");
    assert!(server.tls.enable_ssl && !server.tls.verify_hostnames);
    for (path, expected) in [
        (&server.tls.pemtrustedcas_filepath, "/config/ca.pem"),
        (&server.tls.pemcert_filepath, "/config/cert.pem"),
        (&server.tls.pemkey_filepath, "/key.pem"),
    ] {
        assert_eq!(path.as_deref(), Some(Path::new(expected)));
    }
    assert!(!format!("{ldap:?}").contains("12345"));
    let place = |base: &str, filter: &str| Base {
        base: base.to_owned(),
        filter: filter.to_owned(),
    };
    assert!(ldap.users.all);
    let expected = [place("ou=a", "(cn={0})"), place("ou=b", "(uid={0})")];
    assert_eq!(ldap.users.bases, expected);

    let roles = roles(config);
    assert_eq!(roles.users.bases, expected);
    assert_eq!(roles.bases, [place("ou=groups", "(member={0})")]);
    assert_eq!(roles.named_by, ["memberOf", "ou"]);
    assert_eq!((roles.name, roles.depth), (None, 3));
}

#[rstest]
#[case::anyone(json!({"trust_all": true}), "trust_all is not supported")]
#[case::both(json!({"enable_ssl": true, "enable_start_tls": true}), "exclude each other")]
#[case::nowhere(json!({"hosts": []}), "hosts is empty")]
#[case::unknown(json!({"user_base": "x"}), "unknown setting user_base")]
#[case::alias(json!({"cert_alias": "x"}), "unknown setting cert_alias")]
#[case::kind(json!({"password": {"changeme": 1}}), "password is not a text")]
#[case::flag(json!({"enable_ssl": "changeme"}), "enable_ssl is not true or false")]
#[case::number(json!({"connect_timeout": "changeme"}), "connect_timeout is not a whole number")]
#[case::list(json!({"hosts": [["changeme"]]}), "hosts is not a list of texts")]
#[case::places(json!({"users": {"a": {"base": []}}}), "users is not a list of places")]
fn settings_that_cannot_be_used_are_refused(#[case] config: Value, #[case] why: &str) {
    let refusal = users(config).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
    assert!(!refusal.contains("changeme"), "{refusal}");
}

#[test]
fn start_tls_begins_without() {
    let ldap = users(json!({"enable_start_tls": true})).expect("a directory");
    assert_eq!(ldap.server.urls, ["ldap://localhost"]);
    assert!(ldap.server.start_tls && ldap.server.tls.enable_ssl);
}

#[rstest]
#[case::one("(uid={0})", &["ann"], "(uid=ann)")]
#[case::all("(|(a={0})(b={1})(c={2})(d={0}))", &["x", "y", "z"], "(|(a=x)(b=y)(c=z)(d=x))")]
#[case::not_given("(a={1})", &["x"], "(a=)")]
#[case::other_braces("({3}={0}{)", &["x"], "({3}=x{)")]
#[case::no_filter_inside("(uid={0})", &["*)(uid=\\\0"], "(uid=\\2a\\29\\28uid=\\5c\\00)")]
#[case::no_place_inside("(a={0})(b={1})", &["{1}", "y"], "(a={1})(b=y)")]
#[case::other_letters("(uid={0})", &["Zoë"], "(uid=Zoë)")]
fn a_filter_takes_values_but_no_meaning(
    #[case] filter: &str,
    #[case] values: &[&str],
    #[case] expected: &str,
) {
    let base = Base {
        base: String::new(),
        filter: filter.to_owned(),
    };
    assert_eq!(base.filter(values), expected);
}

#[rstest]
#[case::an_attribute(json!({"username_attribute": "UID"}), "ann")]
#[case::the_first_value(json!({"username_attribute": "mail"}), "ann@example.org")]
#[case::unset(json!({}), "cn=Ann Smith,ou=people,dc=example,dc=org")]
#[case::missing(json!({"username_attribute": "nope"}), "cn=Ann Smith,ou=people,dc=example,dc=org")]
fn a_user_is_called_as_its_attribute_says(#[case] config: Value, #[case] expected: &str) {
    let user = users(config).expect("a directory").user("ANN", &ann());
    assert_eq!(user.name, expected);
    assert_eq!(user.attributes["ldap.original.username"], "ANN");
    assert_eq!(
        user.attributes["ldap.dn"],
        "cn=Ann Smith,ou=people,dc=example,dc=org"
    );
    let named: Vec<String> = user.named_attributes().map(|(name, _)| name).collect();
    assert_eq!(named[0], "attr.ldap.mail");
    assert_eq!(user.attributes["attr.ldap.mail"], "ann@example.org");
}

#[rstest]
#[case::short_ones(json!({}), &["mail", "title", "uid"])]
#[case::longer(json!({"custom_attr_maxval_len": 40}), &["description", "mail", "title", "uid"])]
#[case::none(json!({"custom_attr_maxval_len": 0}), &[])]
#[case::allowed(json!({"custom_attr_allowlist": ["m*", "uid"]}), &["mail", "uid"])]
#[case::the_old_name(json!({"custom_attr_whitelist": "uid"}), &["uid"])]
fn short_attributes_are_there_for_roles(#[case] config: Value, #[case] expected: &[&str]) {
    let user = users(config).expect("a directory").user("ann", &ann());
    let names = user.attributes.keys();
    let names: Vec<&str> = names
        .filter_map(|name| name.strip_prefix("attr.ldap."))
        .collect();
    assert_eq!(names, expected);
}

#[test]
fn an_entry_names_roles() {
    let roles = roles(json!({"userrolename": "seeAlso,ou", "userroleattribute": "uid"}));
    let entry = entry(
        "uid=ann",
        &[
            ("SEEALSO", &["cn=staff,dc=org", "2.5.4.3=x"]),
            ("ou", &["dev,ops", "=x", "a b=c", "7"]),
            ("uid", &["u"]),
        ],
    );
    let (dns, names) = roles.named(&entry);
    assert_eq!(dns, ["cn=staff,dc=org", "2.5.4.3=x"]);
    assert_eq!(names, ["dev,ops", "=x", "a b=c", "7"]);
    assert_eq!(roles.places("ann", &entry), ["uid=ann", "ann", "u"]);
}

#[test]
fn roles_have_the_names_that_are_not_excluded() {
    let found = [
        entry("cn=a", &[("cn", &["admins", "second"])]),
        entry("cn=b", &[("cn", &["staff"])]),
        entry("cn=c", &[]),
        entry("cn=d", &[("cn", &[""])]),
    ];
    let of = |config: Value| roles(config).names(&found, vec!["own".to_owned(), "admins".into()]);
    assert_eq!(of(json!({"rolename": "cn"})), ["admins", "own", "staff"]);
    assert_eq!(
        of(json!({"rolename": "cn", "exclude_roles": ["st*", "own"]})),
        ["admins"]
    );
    assert_eq!(
        of(json!({"rolename": "dn"})),
        ["admins", "cn=a", "cn=b", "cn=c", "cn=d", "own"]
    );
}

#[test]
fn users_and_roles_can_be_left_out() {
    let roles = roles(json!({
        "skip_users": ["admin", "cn=*,ou=machines"],
        "nested_role_filter": "cn=staff,*",
        "rolesearch_enabled": false,
    }));
    assert!(roles.skips("admin") && roles.skips("cn=a,ou=machines") && !roles.skips("ann"));
    assert!(!roles.goes_on("cn=staff,dc=org") && roles.goes_on("cn=all,dc=org"));
    assert!(roles.bases.is_empty());
}

use rstest::rstest;

use super::*;

const META: &str = "_meta: {type: config, config_version: 2}\n";

fn parsed(text: &str) -> Result<Authc, String> {
    parse(&format!("{META}{text}"), Path::new("/config"), &|name| {
        (name == "KEY").then(|| "Y2hhbmdlbWUtY2hhbmdlbWUtY2hhbmdlbWUtY2hhbmdlbWU=".to_owned())
    })
    .map_err(|err| err.0)
}

/// A shortened copy of the file that OpenSearch 3.10.1 ships: everything but internal users is off.
const SHIPPED: &str = "
config:
  dynamic:
    http:
      anonymous_auth_enabled: false
      xff: {enabled: false, internalProxies: '192\\.168\\.0\\.10'}
    authc:
      kerberos_auth_domain:
        http_enabled: false
        transport_enabled: false
        order: 6
        http_authenticator: {type: kerberos, challenge: true, config: {krb_debug: false}}
        authentication_backend: {type: noop}
      basic_internal_auth_domain:
        description: \"Authenticate via HTTP Basic against internal users database\"
        http_enabled: true
        transport_enabled: true
        order: 4
        http_authenticator: {type: basic, challenge: true}
        authentication_backend: {type: intern}
    authz:
      roles_from_another_ldap:
        http_enabled: false
        authorization_backend: {type: ldap}
";

#[test]
fn the_file_opensearch_ships_means_internal_users() {
    let authc = parsed(SHIPPED).expect("the shipped file");
    assert!(authc.unread.is_empty() && authc.roles.is_empty());
    let [domain] = authc.domains.as_slice() else {
        panic!("{:?}", authc.domains);
    };
    assert_eq!(domain.name, "basic_internal_auth_domain");
    assert!(domain.challenge);
    assert!(matches!(domain.method, Method::Internal));
}

#[test]
fn domains_are_tried_in_order_and_ask_as_told() {
    let authc = parsed(
        "
config:
  dynamic:
    kibana: {multitenancy_enabled: false}
    authc:
      a: {order: 2, http_authenticator: {type: basic, challenge: false}, authentication_backend: {type: internal}}
      b: {order: 1, http_authenticator: {type: jwt, config: {signing_key: '${env.KEY}'}}, authentication_backend: {type: noop}}
",
    )
    .expect("two domains");
    let domains: Vec<_> = authc
        .domains
        .iter()
        .map(|domain| (domain.name.as_str(), domain.challenge))
        .collect();
    assert_eq!(domains, [("b", true), ("a", false)]);
    assert_eq!(authc.unread, ["kibana"]);
}

#[rstest]
#[case::on("{anonymous_auth_enabled: true}", true)]
#[case::off("{anonymous_auth_enabled: false}", false)]
#[case::unset("{}", false)]
fn anonymous_requests_are_for_the_file_to_allow(#[case] http: &str, #[case] expected: bool) {
    let authc = parsed(&format!(
        "config: {{dynamic: {{http: {http}, authc: {{b: {{http_authenticator: {{type: basic}}}}}}}}}}"
    ));
    assert_eq!(authc.expect("a domain").anonymous, expected);
    assert!(!Authc::default().anonymous);
}

#[rstest]
#[case::proxy("proxy", "")]
#[case::extended("extended-proxy", ", attr_header_prefix: x-ext-")]
fn a_proxy_signs_users_in(#[case] kind: &str, #[case] more: &str) {
    let authc = parsed(&format!(
        "config: {{dynamic: {{http: {{xff: {{enabled: true}}}}, authc: {{p: {{http_authenticator: {{type: {kind}, \
         config: {{user_header: x-user{more}}}}}, authentication_backend: {{type: noop}}}}}}}}}}"
    ))
    .expect("a proxy");
    assert!(authc.xff.is_some());
    assert!(matches!(authc.domains[0].method, Method::Proxy(_)));
    assert!(parsed(SHIPPED).expect("the shipped file").xff.is_none());
}

#[test]
fn a_kerberos_ticket_signs_users_in() {
    let authc = parsed(
        "config: {dynamic: {authc: {k: {http_authenticator: {type: kerberos}, authentication_backend: {type: noop}}}}}",
    )
    .expect("kerberos");
    assert!(authc.domains[0].challenge);
    assert!(matches!(authc.domains[0].method, Method::Kerberos(_)));
}

#[test]
fn a_client_certificate_signs_users_in() {
    let file = |setting: &str| {
        parsed(&format!(
            "config: {{dynamic: {{authc: {{c: {{http_authenticator: {{type: clientcert, config: {{{setting}: cn}}}}, \
             authentication_backend: {{type: noop}}}}}}}}}}"
        ))
    };
    let authc = file("username_attribute").expect("a client certificate");
    assert!(matches!(authc.domains[0].method, Method::ClientCert(_)));
    let refusal = file("name_attribute").expect_err("no such setting");
    assert!(refusal.contains("name_attribute"), "{refusal}");
}

#[rstest]
#[case::proxy_without_addresses(
    "{authc: {p: {http_authenticator: {type: proxy, config: {user_header: x}}, authentication_backend: {type: noop}}}}",
    "authc.p: a proxy needs http.xff.enabled"
)]
#[case::addresses(
    "{http: {xff: {enabled: true, internalProxies: '('}}}",
    "http.xff.internalProxies: "
)]
#[case::off("{disable_rest_auth: true}", "disable_rest_auth is not supported")]
#[case::none("{authc: {}}", "no authentication domain in authc is on")]
#[case::another_way(
    "{authc: {k: {http_authenticator: {type: hosts}, authentication_backend: {type: noop}}}}",
    "authc.k: the http_authenticator [hosts] with the authentication_backend [noop] is not supported"
)]
#[case::tokens_of_internal_users(
    "{authc: {j: {http_authenticator: {type: jwt}}}}",
    "authc.j: the http_authenticator [jwt] with the authentication_backend [intern] is not supported"
)]
#[case::no_key(
    "{authc: {j: {http_authenticator: {type: jwt}, authentication_backend: {type: noop}}}}",
    "authc.j: signing_key or jwks_uri is missing"
)]
#[case::unset(
    "{authc: {j: {http_authenticator: {type: jwt, config: {signing_key: '${env.NONE}'}}, authentication_backend: {type: noop}}}}",
    "authc.j: the environment variable NONE is not set"
)]
fn what_edgewit_does_not_have_is_refused(#[case] dynamic: &str, #[case] why: &str) {
    let refusal = parsed(&format!("config: {{dynamic: {dynamic}}}")).expect_err("refused");
    assert!(refusal.starts_with("config.yml: "), "{refusal}");
    assert!(refusal.contains(why), "{refusal}");
}

#[test]
fn a_file_needs_its_header_and_a_missing_file_means_internal_users() {
    let refusal = parse("config: {}", Path::new(""), &|_| None).expect_err("refused");
    assert!(refusal.0.contains("config.yml has no _meta"), "{refusal}");

    let dir = tempfile::tempdir().expect("a directory");
    let authc = read(dir.path(), &|_| None).expect("no file");
    assert!(matches!(authc.domains[0].method, Method::Internal));
    fs::write(dir.path().join(FILE), format!("{META}{SHIPPED}")).expect("a file");
    let authc = read(dir.path(), &|_| None).expect("the file");
    assert!(authc.unread.is_empty() && authc.roles.is_empty());

    fs::remove_file(dir.path().join(FILE)).expect("no file");
    fs::create_dir(dir.path().join(FILE)).expect("a directory in its place");
    let refusal = read(dir.path(), &|_| None).expect_err("refused");
    assert!(refusal.0.starts_with("cannot read "), "{refusal}");
}

#[test]
fn directories_sign_users_in_and_give_roles() {
    let authc = parsed(
        "
config:
  dynamic:
    authc:
      a: {http_authenticator: {type: basic}, authentication_backend: {type: ldap, config: {hosts: ['ldap:389'], password: '${env.KEY}'}}}
    authz:
      off: {http_enabled: false, authorization_backend: {type: other}}
      none: {authorization_backend: {type: noop}, http_enabled: true, transport_enabled: true, description: none}
      own: {authorization_backend: {type: intern}}
      groups: {authorization_backend: {type: ldap, config: {hosts: 'ldap:389'}}}
",
    )
    .expect("a directory");
    let Method::Ldap(ldap) = &authc.domains[0].method else {
        panic!("{:?}", authc.domains);
    };
    assert_eq!(ldap.server.urls, ["ldap://ldap:389"]);
    let [(name, roles)] = authc.roles.as_slice() else {
        panic!("{:?}", authc.roles);
    };
    assert_eq!(name, "groups");
    assert_eq!(roles.server.urls, ["ldap://ldap:389"]);
}

#[rstest]
#[case::backend(
    "{type: other}",
    "authz.r: the authorization_backend [other] is not supported"
)]
#[case::setting(
    "{type: ldap, config: {rolbase: x}}",
    "authz.r: unknown setting rolbase"
)]
#[case::field(
    "{type: noop}, skipped_users: [ann]",
    "authz.r: unknown field `skipped_users`"
)]
fn roles_from_elsewhere_are_refused(#[case] backend: &str, #[case] why: &str) {
    let text = format!(
        "config: {{dynamic: {{authc: {{b: {{http_authenticator: {{type: basic}}}}}}, authz: {{r: \
         {{authorization_backend: {backend}}}}}}}}}"
    );
    let refusal = parsed(&text).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
}

#[rstest]
#[case::unset("", OnForbidden::Refuse)]
#[case::on("do_not_fail_on_forbidden: true", OnForbidden::LeaveOut)]
#[case::empty(
    "do_not_fail_on_forbidden: true\n    do_not_fail_on_forbidden_empty: true",
    OnForbidden::LeaveOutAll
)]
#[case::empty_alone("do_not_fail_on_forbidden_empty: true", OnForbidden::Refuse)]
fn forbidden_indices_are_refused_or_left_out(#[case] said: &str, #[case] expected: OnForbidden) {
    let domain = "{http_authenticator: {type: basic}, authentication_backend: {type: internal}}";
    let file = format!("config:\n  dynamic:\n    authc: {{basic: {domain}}}\n    {said}\n");
    let authc = parsed(&file);
    let authc = authc.expect("a file");
    assert_eq!(authc.on_forbidden, expected);
    assert!(authc.unread.is_empty());
}

#[rstest]
#[case::left_out("{}", Ok(false))]
#[case::off("{enabled: false, signing_key: '%', x: 1}", Ok(false))]
#[case::on(
    "{enabled: true, signing_key: '${env.KEY}${env.KEY:-}'}",
    Err("signing_key is not in Base64")
)]
#[case::a_short_key(
    "{enabled: true, signing_key: '${env.KEY}'}",
    Err("signing_key is too short: it needs 512 bits")
)]
#[case::no_variable(
    "{enabled: true, signing_key: '${env.NONE}'}",
    Err("the environment variable NONE is not set")
)]
fn tokens_on_behalf_of_users_need_keys(
    #[case] section: &str,
    #[case] expected: Result<bool, &str>,
) {
    let authc = "authc: {basic: {http_authenticator: {type: basic}, authentication_backend: {type: intern}}}";
    let text = format!("config: {{dynamic: {{on_behalf_of: {section}, {authc}}}}}");
    let expected = expected.map_err(|why| format!("config.yml: on_behalf_of: {why}"));
    assert_eq!(
        parsed(&text).map(|authc| authc.on_behalf.is_some()),
        expected
    );
}

#[test]
fn a_value_of_the_wrong_type_is_not_told() {
    let refusal =
        parsed("config: {dynamic: {authc: {b: {order: '${env.KEY}'}}}}").expect_err("refused");
    let why = "config.yml: authc.b: invalid type: string \"${KEY}\", expected i64";
    assert_eq!(refusal, why);
}

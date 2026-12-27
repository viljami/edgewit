use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::by_default(json!({}), "ann/admin")]
#[case::stripped(json!({"strip_realm_from_principal": true, "krb_debug": false}), "ann/admin")]
#[case::whole(json!({"strip_realm_from_principal": false}), "ann/admin@EXAMPLE.TEST")]
fn a_ticket_names_its_user(#[case] config: Value, #[case] expected: &str) {
    let config = config.as_object().cloned().unwrap_or_default();
    let name = Name {
        realm: "EXAMPLE.TEST".to_owned(),
        parts: vec!["ann".to_owned(), "admin".to_owned()],
    };
    let user = Kerberos::new(config).expect("settings").user(&name);
    assert_eq!(user.name, expected);
    assert_eq!(user.backend_roles, [""; 0]);
}

#[test]
fn an_unknown_setting_is_refused() {
    let config = json!({"acceptor_principal": "HTTP/localhost"});
    let refusal = Kerberos::new(config.as_object().cloned().unwrap_or_default());
    assert!(refusal.unwrap_err().contains("acceptor_principal"));
}

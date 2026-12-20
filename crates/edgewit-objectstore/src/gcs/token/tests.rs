use super::*;

fn refused(json: &str) -> String {
    Credentials::from_json(json.as_bytes()).unwrap_err()
}

#[test]
fn a_key_file_needs_an_email_and_an_rsa_key() {
    assert!(refused("not json").starts_with("not a service account key file"));
    assert_eq!(
        refused(r#"{"private_key": "x"}"#),
        "the key file has no client_email"
    );
    assert_eq!(
        refused(r#"{"client_email": "edgewit@test.invalid"}"#),
        "the key file has no private_key"
    );
    assert!(
        refused(r#"{"client_email": "e", "private_key": "!!"}"#)
            .starts_with("the private_key is no PEM")
    );
    assert!(
        refused(r#"{"client_email": "e", "private_key": "dGVzdC1rZXk="}"#)
            .starts_with("the private_key is no usable RSA key")
    );
}

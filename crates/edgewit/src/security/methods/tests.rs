//! Where the ways to sign in come from at a start.

use std::{fs, path::Path};

use serde_json::json;
use tempfile::TempDir;

use super::{Methods, Place};
use crate::{
    config::security::Security,
    security::store::{self, SIGN_IN_FILE, Store},
};

const CONFIG: &str = "_meta: {type: config, config_version: 2}
config: {dynamic: {authc: {of_the_file: {http_authenticator: {type: basic}}}}}
";

fn store(dir: &Path) -> Store {
    let password = Some("changeme-Correct-Horse-7");
    let loaded = store::load(&Security::default(), dir, password);
    loaded.expect("a store").1
}

/// The names of the domains at a start with `place`, or why it fails.
fn domains(store: &Store, place: &Place) -> Result<Vec<String>, String> {
    let methods = Methods::load(store, place)?;
    let domains = methods.authc.domains.into_iter();
    Ok(domains.map(|domain| domain.name).collect())
}

fn dirs() -> (TempDir, TempDir, Place) {
    let config = tempfile::tempdir().expect("a directory");
    let place = Place {
        config_dir: Some(config.path().to_owned()),
        ..Place::default()
    };
    (config, tempfile::tempdir().expect("a directory"), place)
}

#[test]
fn what_the_rest_api_made_comes_before_the_file() {
    let (config, data, place) = dirs();
    let store = store(data.path());
    let internal = Ok(vec!["basic_internal_auth_domain".to_owned()]);
    assert_eq!(domains(&store, &Place::default()), internal);
    assert_eq!(domains(&store, &place), internal);
    fs::write(config.path().join("config.yml"), CONFIG).expect("a file");
    assert_eq!(domains(&store, &place), Ok(vec!["of_the_file".to_owned()]));

    let changed = json!({"authc": {"of_the_api": {"http_authenticator": {"type": "basic"}}}});
    let write = |text: String| store.write(SIGN_IN_FILE, text.as_bytes()).expect("a file");
    write(changed.to_string());
    assert_eq!(domains(&store, &place), Ok(vec!["of_the_api".to_owned()]));

    write(json!({"authc": {}}).to_string());
    let why = domains(&store, &place).expect_err("a refusal");
    assert!(
        why.starts_with("sign_in.json: no authentication domain"),
        "{why}"
    );
    write("[]".to_owned());
    let why = domains(&store, &place).expect_err("a refusal");
    assert!(why.starts_with("sign_in.json: invalid type"), "{why}");
}

#[test]
fn a_certificate_of_a_client_needs_an_authority() {
    let (config, data, mut place) = dirs();
    let clients = CONFIG.replace(
        "{type: basic}",
        "{type: clientcert}, authentication_backend: {type: noop}",
    );
    fs::write(config.path().join("config.yml"), clients).expect("a file");
    let store = store(data.path());
    let why = domains(&store, &place).expect_err("a refusal");
    assert!(why.contains("clientcert needs tls.client_ca_file"), "{why}");
    place.has_client_authority = true;
    assert_eq!(domains(&store, &place), Ok(vec!["of_the_file".to_owned()]));
}

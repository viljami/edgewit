//! Parsing `plugins.sidecars` (ADR 0051).

use std::collections::BTreeSet;

use rstest::rstest;

use super::{Plugins, Sidecar};

fn plugins(entries: &[&str]) -> Plugins {
    Plugins {
        sidecars: entries.iter().map(|entry| (*entry).to_owned()).collect(),
        ..Plugins::default()
    }
}

#[rstest]
#[case::host_and_port("_reporting=http://reports:9300", "_reporting", "http://reports:9300")]
#[case::trailing_slash(
    "_reporting=http://127.0.0.1:9300/",
    "_reporting",
    "http://127.0.0.1:9300"
)]
#[case::spaces(
    " _my-plugin_2 = http://localhost:8080 ",
    "_my-plugin_2",
    "http://localhost:8080"
)]
#[case::no_port("_reporting=http://reports", "_reporting", "http://reports")]
fn takes_a_name_and_an_http_url(#[case] entry: &str, #[case] name: &str, #[case] url: &str) {
    assert_eq!(
        plugins(&[entry]).parsed(),
        Ok(vec![Sidecar {
            name: name.to_owned(),
            url: url.to_owned(),
        }])
    );
}

#[test]
fn none_by_default() {
    assert_eq!(Plugins::default().parsed(), Ok(Vec::new()));
    assert_eq!(Plugins::default().timeout_secs, 60);
}

#[rstest]
#[case::no_equals("_reporting", "entry 1 must be <name>=http://<host>:<port>")]
#[case::no_underscore("alerting=http://a:1", "entry 1: the name must be _")]
#[case::only_underscore("_=http://a:1", "entry 1: the name must be _")]
#[case::upper_case("_Alerting=http://a:1", "entry 1: the name must be _")]
#[case::slash("_a/b=http://a:1", "entry 1: the name must be _")]
#[case::built_in(
    "_sql=http://a:1",
    "sidecar [_sql]: _plugins/_sql is served by Edgewit itself"
)]
#[case::security("_security=http://a:1", "is served by Edgewit itself")]
#[case::https("_a=https://a:1", "sidecar [_a]: the URL must be http://<host>:<port>")]
#[case::path("_a=http://a:1/base", "the URL must be")]
#[case::query("_a=http://a:1/?x=1", "the URL must be")]
#[case::no_scheme("_a=a:1", "the URL must be")]
#[case::empty_url("_a=", "the URL must be")]
fn refuses(#[case] entry: &str, #[case] reason: &str) {
    let err = plugins(&[entry]).parsed().expect_err("refused");
    assert!(err.contains(reason), "{err}");
}

/// Every `/_plugins/<name>` in Edgewit's own API document, so that a new API cannot be left out of the list.
#[test]
fn refuses_the_name_of_every_api_edgewit_serves() {
    let document = crate::documented_routes().into_openapi();
    let served: BTreeSet<&str> = document
        .paths
        .paths
        .keys()
        .filter_map(|path| path.strip_prefix("/_plugins/")?.split('/').next())
        .filter(|name| name.starts_with('_'))
        .collect();
    assert!(served.contains("_alerting"), "{served:?}");
    let taken: Vec<&str> = served
        .into_iter()
        .filter(|name| {
            plugins(&[&format!("{name}=http://a:1")]).parsed()
                != Err(format!(
                    "sidecar [{name}]: _plugins/{name} is served by Edgewit itself"
                ))
        })
        .collect();
    assert_eq!(taken, Vec::<&str>::new(), "a sidecar can take these");
}

#[test]
fn never_echoes_credentials() {
    let err = plugins(&["_a=http://user:test-secret@a:1"])
        .parsed()
        .expect_err("refused");
    assert!(err.contains("no credentials"), "{err}");
    assert!(!err.contains("test-secret"), "{err}");
}

#[test]
fn refuses_a_name_twice() {
    let err = plugins(&["_a=http://a:1", "_a=http://b:2"])
        .parsed()
        .expect_err("refused");
    assert_eq!(err, "sidecar [_a] is listed twice");
}

#[test]
fn names_the_position_of_a_bad_entry() {
    let err = plugins(&["_a=http://a:1", "b"])
        .parsed()
        .expect_err("refused");
    assert!(err.starts_with("entry 2 "), "{err}");
}

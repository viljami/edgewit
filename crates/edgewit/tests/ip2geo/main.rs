//! Datasources of `ip2geo` (ADR 0441), with their manifests and databases on a server of this process. The answers and
//! the documents are those of OpenSearch 3.10.1 for the same files.

mod setup;

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::setup::{API, App, DENIED, app};

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn a_datasource_tells_where_addresses_are(#[future(awt)] app: App) {
    app.create("t", "m").await;
    let kept = app.settled("t").await;
    assert_eq!(kept["state"], "AVAILABLE", "{kept}");
    assert_eq!(kept["update_interval_in_days"], 3);
    let database = json!({
        "provider": "test", "sha256_hash": "m", "updated_at_in_epoch_millis": 1_700_000_000_000_i64,
        "valid_for_in_days": 30, "fields": ["country_iso_code", "city_name"],
    });
    assert_eq!(kept["database"], database);
    assert!(kept["update_stats"]["last_succeeded_at_in_epoch_millis"].is_i64());

    app.pipeline("t").await;
    let documents = [
        (
            json!("1.1.1.1"),
            json!({"country_iso_code": "AU", "city_name": "Brisbane"}),
        ),
        (json!("8.8.8.8"), json!({"country_iso_code": "US"})),
        (
            json!("2001:4860::1"),
            json!({"country_iso_code": "US", "city_name": "Mountain \"View\""}),
        ),
        (json!("9.9.9.9"), Value::Null),
        (
            json!(["9.9.9.9", "8.8.8.8"]),
            json!([{"country_iso_code": "US"}]),
        ),
    ];
    let lines = documents.iter().enumerate().map(|(id, (ip, _))| {
        let (action, source) = (json!({"index": {"_id": id.to_string()}}), json!({"ip": ip}));
        format!("{action}\n{source}\n")
    });
    let written = app
        .ok(
            "POST /visits/_bulk?pipeline=t",
            lines.collect::<String>().into(),
        )
        .await;
    assert_eq!(written["errors"], false, "{written}");
    for (id, (_, place)) in documents.iter().enumerate() {
        let kept = app.ok(&format!("GET /visits/_doc/{id}"), Value::Null).await;
        assert_eq!(kept["_source"]["ip2geo"], *place, "{id}");
    }
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_datasource_reads_its_new_database_when_its_time_comes(#[future(awt)] app: App) {
    app.create("t", "m").await;
    app.settled("t").await;
    let settings = format!("PUT {API}/t/_settings");
    let changes = [
        (json!({}), "Validation Failed: 1: no values to update;"),
        (
            json!({"update_interval_in_days": 30}),
            "updateInterval 30 should be smaller than 30",
        ),
        (
            json!({"endpoint": app.address("less")}),
            "new fields [[country_iso_code]] does not contain all old fields [[country_iso_code, city_name]]",
        ),
        (
            json!({"endpoint": app.address("short")}),
            "updateInterval 3 should be smaller than 2",
        ),
    ];
    for (change, why) in changes {
        assert_eq!(
            app.refused(&settings, change).await,
            (StatusCode::BAD_REQUEST, why.to_owned())
        );
    }
    let change = json!({"endpoint": app.address("m2"), "update_interval_in_days": 5});
    app.ok(&settings, change).await;
    let kept = app.shown("t").await;
    assert_eq!(kept["endpoint"], app.address("m2"));
    assert_eq!(kept["update_interval_in_days"], 5);
    assert_eq!(kept["database"]["sha256_hash"], "m");
    // Its time has come.
    app.make_due("t").await;
    let kept = app
        .until(|kept| kept["database"]["sha256_hash"] == "m2")
        .await;
    assert_eq!(kept["state"], "AVAILABLE");
    app.pipeline("t").await;
    app.ok("PUT /visits/_doc/1?pipeline=t", json!({"ip": "1.1.1.1"}))
        .await;
    let kept = app.ok("GET /visits/_doc/1", Value::Null).await;
    assert_eq!(kept["_source"]["ip2geo"]["city_name"], "Sydney");
    assert_eq!(app.databases().await, 1, "the old database is gone");
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn a_datasource_in_use_stays(#[future(awt)] app: App) {
    app.create("t", "m").await;
    app.settled("t").await;
    app.pipeline("t").await;
    let delete = format!("DELETE {API}/t");
    let why = "datasource is being used by one of processors".to_owned();
    assert_eq!(
        app.refused(&delete, Value::Null).await,
        (StatusCode::BAD_REQUEST, why)
    );
    app.ok("DELETE /_ingest/pipeline/t", Value::Null).await;
    app.ok(&delete, Value::Null).await;
    assert_eq!(
        app.ok(&format!("GET {API}"), Value::Null).await,
        json!({"datasources": []})
    );
    assert_eq!(app.databases().await, 0);
    let gone = (StatusCode::NOT_FOUND, "no such datasource exist".to_owned());
    assert_eq!(app.refused(&delete, Value::Null).await, gone);
}

#[rstest]
#[case::one_field("one")]
#[case::no_file("other")]
#[case::no_archive("gone")]
#[case::uneven("uneven")]
#[case::wrong_network("badip")]
#[tokio::test(flavor = "multi_thread")]
async fn a_database_that_cannot_be_read_fails_its_datasource(
    #[future(awt)] app: App,
    #[case] file: &str,
) {
    app.create("t", file).await;
    let kept = app.settled("t").await;
    assert_eq!(
        (&kept["state"], &kept["database"]),
        (&json!("CREATE_FAILED"), &json!({}))
    );
    assert!(kept["update_stats"]["last_failed_at_in_epoch_millis"].is_i64());
    assert_eq!(app.databases().await, 0);
    app.pipeline("t").await;
    let write = app
        .refused("PUT /visits/_doc/1?pipeline=t", json!({"ip": "1.1.1.1"}))
        .await;
    let why = "datasource t is not in an available state, current state is CREATE_FAILED.";
    assert_eq!(write, (StatusCode::INTERNAL_SERVER_ERROR, why.to_owned()));
}

#[rstest]
#[case::too_old("short", "updateInterval 3 should be smaller than 2")]
#[case::no_url("nourl", "Error occurred while reading a file from {}: Required [url]")]
#[case::bad_url(
    "badurl",
    "Invalid URL format is provided for url field in the manifest file"
)]
#[case::moved(
    "moved",
    "Error occurred while reading a file from {}: HTTP redirects are not allowed. \
    URL [{}] attempted to redirect to [/m.json] with status code [307]"
)]
#[case::missing(
    "missing",
    "Error occurred while reading a file from {}: {} answered 404 Not Found"
)]
#[tokio::test(flavor = "multi_thread")]
async fn a_manifest_that_cannot_be_used_is_refused(
    #[future(awt)] app: App,
    #[case] file: &str,
    #[case] why: &str,
) {
    let endpoint = app.address(file);
    let refused = app
        .refused(&format!("PUT {API}/t"), json!({"endpoint": endpoint}))
        .await;
    assert_eq!(
        refused,
        (StatusCode::BAD_REQUEST, why.replace("{}", &endpoint))
    );
    assert_eq!(
        app.ok(&format!("GET {API}/t"), Value::Null).await,
        json!({"datasources": []})
    );
}

#[rstest]
#[tokio::test(flavor = "multi_thread")]
async fn a_denied_network_is_not_asked(#[future(awt)] app: App) {
    app.create("t", "inside").await;
    // The manifest may be read, but not the database that it names.
    assert_eq!(app.settled("t").await["state"], "CREATE_FAILED");
    app.ok(
        "PUT /_cluster/settings",
        json!({"persistent": {DENIED: null}}),
    )
    .await;
    let body = json!({"endpoint": app.address("m")});
    let why = format!("given endpoint is blocked by deny list in cluster setting {DENIED}");
    assert_eq!(
        app.refused(&format!("PUT {API}/u"), body).await,
        (StatusCode::BAD_REQUEST, why)
    );
}

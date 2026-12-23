//! The `geoip` ingest processor, as far as OpenSearch 3.10.1 answers without its own databases, which Edgewit does not
//! ship. What it says about an address is in `edgewit-core`'s tests, recorded from OpenSearch with the same databases.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/geoip/>

use serde_json::json;

use crate::call::refused;

#[tokio::test]
async fn wrong_options_of_geoip_are_refused_as_opensearch_refuses_them() {
    let cases = [
        (json!({}), "[field] required property is missing"),
        (
            json!({"field": "a", "database_file": "x.mmdb"}),
            "[database_file] database file [x.mmdb] doesn't exist",
        ),
        (
            json!({"field": "a", "database_file": "../x.mmdb"}),
            "[database_file] database file [../x.mmdb] doesn't exist",
        ),
        (
            json!({"field": "a", "database_file": 5}),
            "[database_file] property isn't a string, but of type [java.lang.Integer]",
        ),
        (
            json!({"field": "a", "properties": "ip"}),
            "[properties] property isn't a list, but of type [java.lang.String]",
        ),
        (
            json!({"field": "a", "first_only": "x"}),
            "[first_only] property isn't a boolean, but of type [java.lang.String]",
        ),
        (
            json!({"field": "a", "ignore_missing": 1}),
            "[ignore_missing] property isn't a boolean, but of type [java.lang.Integer]",
        ),
    ];
    for (options, reason) in cases {
        let body = json!({"processors": [{"geoip": options}]}).to_string();
        assert_eq!(
            refused("PUT", "/_ingest/pipeline/geoip-refused", Some(&body)).await,
            (400, "parse_exception".to_owned(), reason.to_owned())
        );
    }
}

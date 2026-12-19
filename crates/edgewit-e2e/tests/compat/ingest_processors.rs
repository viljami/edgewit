//! Ingest processors, as OpenSearch 3.10.1 runs them in `_simulate`.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/index-processors/>

use serde_json::{Value, json};

use crate::call::ok;

/// Runs `processor` on a document with `source` through `_simulate`: the source after it, or the error's reason.
pub(crate) async fn simulate(processor: &Value, source: &Value) -> Result<Value, String> {
    let body =
        json!({"pipeline": {"processors": [processor]}, "docs": [{"_source": source}]}).to_string();
    let answer = ok("POST", "/_ingest/pipeline/_simulate", Some(&body)).await;
    let doc = &answer["docs"][0];
    match doc.get("doc") {
        Some(doc) => Ok(doc["_source"].clone()),
        None => Err(doc["error"]["reason"]
            .as_str()
            .unwrap_or_default()
            .to_owned()),
    }
}

#[tokio::test]
async fn processors_that_move_fields_act_as_opensearch_does() {
    let cases = [
        (
            json!({"set": {"field": "a", "value": "{{b}}-x"}}),
            json!({"b": "<\"&>"}),
            Ok(json!({"a": "<\\\"&>-x", "b": "<\"&>"})),
        ),
        (
            json!({"set": {"field": "{{b}}", "value": "{{{c}}}"}}),
            json!({"b": "d", "c": "\""}),
            Ok(json!({"b": "d", "c": "\"", "d": "\""})),
        ),
        (
            json!({"set": {"field": "a", "value": 2, "override": false}}),
            json!({"a": 1}),
            Ok(json!({"a": 1})),
        ),
        (
            json!({"append": {"field": "a", "value": ["b", "a"], "allow_duplicates": false}}),
            json!({"a": "a"}),
            Ok(json!({"a": ["a", "b"]})),
        ),
        (
            json!({"remove": {"field": "q"}}),
            json!({}),
            Err("field [q] doesn't exist"),
        ),
        (
            json!({"remove": {"exclude_field": "a"}}),
            json!({"a": 1, "b": 2}),
            Ok(json!({"a": 1})),
        ),
        (
            json!({"remove_by_pattern": {"field_pattern": "a*"}}),
            json!({"a": 1, "ab": 2, "b": 3}),
            Ok(json!({"b": 3})),
        ),
        (
            json!({"rename": {"field": "a", "target_field": "b"}}),
            json!({"a": 1, "b": 2}),
            Err("field [b] already exists"),
        ),
        (
            json!({"copy": {"source_field": "a", "target_field": "c", "remove_source": true}}),
            json!({"a": {"x": 1}}),
            Ok(json!({"c": {"x": 1}})),
        ),
        (
            json!({"dot_expander": {"field": "a.b"}}),
            json!({"a.b": 1, "a": {"b": 2}}),
            Ok(json!({"a": {"b": [2, 1]}})),
        ),
        (
            json!({"lowercase": {"field": "a"}}),
            json!({"a": ["A", 1]}),
            Err(
                "value [1] of type [java.lang.Integer] in list field [a] cannot be cast to [java.lang.String]",
            ),
        ),
        (
            json!({"uppercase": {"field": "a.b"}}),
            json!({"a": "s"}),
            Err("cannot resolve [b] from object of type [java.lang.String] as part of path [a.b]"),
        ),
        (
            json!({"trim": {"field": "a", "ignore_missing": true}}),
            json!({}),
            Ok(json!({})),
        ),
        (
            json!({"urldecode": {"field": "a"}}),
            json!({"a": "a%20b+c"}),
            Ok(json!({"a": "a b c"})),
        ),
    ];
    for (processor, source, expected) in cases {
        let expected = expected.map_err(str::to_owned);
        assert_eq!(
            simulate(&processor, &source).await,
            expected,
            "{processor} on {source}"
        );
    }
}

#[tokio::test]
async fn processors_that_change_values_act_as_opensearch_does() {
    let cases = [
        (
            json!({"convert": {"field": "a", "type": "integer"}}),
            json!({"a": "0x1F"}),
            Ok(json!({"a": 31})),
        ),
        (
            json!({"convert": {"field": "a", "type": "auto"}}),
            json!({"a": ["1", "true", "x"]}),
            Ok(json!({"a": [1, true, "x"]})),
        ),
        (
            json!({"convert": {"field": "a", "type": "boolean"}}),
            json!({"a": "yes"}),
            Err("[yes] is not a boolean value, cannot convert to boolean"),
        ),
        (
            json!({"bytes": {"field": "a"}}),
            json!({"a": "2 gb"}),
            Ok(json!({"a": 2_147_483_648_i64})),
        ),
        (
            json!({"split": {"field": "a", "separator": ","}}),
            json!({"a": ",x,,y,,"}),
            Ok(json!({"a": ["", "x", "", "y"]})),
        ),
        (
            json!({"join": {"field": "a", "separator": "-"}}),
            json!({"a": ["x", 1]}),
            Ok(json!({"a": "x-1"})),
        ),
        (
            json!({"sort": {"field": "a", "order": "desc"}}),
            json!({"a": [1, 3, 2]}),
            Ok(json!({"a": [3, 2, 1]})),
        ),
        (
            json!({"gsub": {"field": "a", "pattern": "(\\d)", "replacement": "<$1>"}}),
            json!({"a": "a1b2"}),
            Ok(json!({"a": "a<1>b<2>"})),
        ),
        (
            json!({"json": {"field": "a", "add_to_root": true}}),
            json!({"a": "{\"x\":1}"}),
            Ok(json!({"a": "{\"x\":1}", "x": 1})),
        ),
        (
            json!({"date": {"field": "a", "formats": ["dd/MMM/yyyy:HH:mm:ss Z"]}}),
            json!({"a": "10/Oct/2000:13:55:36 -0700"}),
            Ok(
                json!({"a": "10/Oct/2000:13:55:36 -0700", "@timestamp": "2000-10-10T20:55:36.000Z"}),
            ),
        ),
        (
            json!({"date": {"field": "a", "formats": ["yyyy-MM-dd"], "timezone": "Europe/Helsinki"}}),
            json!({"a": "2026-07-01"}),
            Ok(json!({"a": "2026-07-01", "@timestamp": "2026-07-01T00:00:00.000+03:00"})),
        ),
        (
            json!({"date": {"field": "a", "formats": ["UNIX"]}}),
            json!({"a": "nope"}),
            Err("unable to parse date [nope]"),
        ),
        (
            json!({"foreach": {"field": "a", "processor": {"uppercase": {"field": "_ingest._value"}}}}),
            json!({"a": ["x", "y"]}),
            Ok(json!({"a": ["X", "Y"]})),
        ),
        (
            json!({"fail": {"message": "bad {{a}}"}}),
            json!({"a": 1}),
            Err("bad 1"),
        ),
    ];
    for (processor, source, expected) in cases {
        let expected = expected.map_err(str::to_owned);
        assert_eq!(
            simulate(&processor, &source).await,
            expected,
            "{processor} on {source}"
        );
    }
}

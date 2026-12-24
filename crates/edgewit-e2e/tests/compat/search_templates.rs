//! Search templates as OpenSearch 3.10.1 answers them (ADR 0220). How a template renders in every detail is in the tests of
//! `edgewit-core`: OpenSearch compiles only 75 different templates in five minutes, so here many are in one.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search-template/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    shapes::refusal,
    stored_scripts::answers,
};

/// The search of the tests: those of a kind, so many of them.
const BY_KIND: &str = r#"{"query": {"term": {"kind": "{{kind}}"}}, "size": {{size}}, "sort": ["n"], "_source": false}"#;

/// `{prefix}-animals` with six documents, and the stored scripts `{prefix}-kind`, which is [`BY_KIND`], and
/// `{prefix}-open`, whose section is not closed.
async fn animals() -> String {
    let prefix = unique_name("tmpl");
    let index = format!("{prefix}-animals");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"kind": {"type": "keyword"}, "n": {"type": "long"}}},
    });
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    for n in 0..6 {
        let kind = if n % 2 == 0 { "fox" } else { "owl" };
        let body = json!({"kind": kind, "n": n}).to_string();
        let (status, _) = call(
            "PUT",
            &format!("/{index}/_doc/{n}?refresh=true"),
            Some(&body),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    for (name, source) in [("kind", BY_KIND), ("open", "{{#a}}")] {
        let body = json!({"script": {"lang": "mustache", "source": source}}).to_string();
        ok("PUT", &format!("/_scripts/{prefix}-{name}"), Some(&body)).await;
    }
    prefix
}

async fn clean(prefix: &str) {
    delete_index_quietly(&format!("{prefix}-animals")).await;
    for name in ["kind", "open"] {
        let _ = call("DELETE", &format!("/_scripts/{prefix}-{name}"), None).await;
    }
}

const SHOWN: &str = "filter_path=hits,status,error,aggregations";

#[tokio::test]
async fn a_template_searches() {
    let prefix = animals().await;
    let params = json!({"kind": "fox", "size": 2});
    let path = |tail: &str| format!("/P-animals/_search/template?{SHOWN}{tail}");
    let inline = |source: Value| Some(json!({"source": source, "params": params}));
    let paths = [
        path(""),
        path("&rest_total_hits_as_int=true"),
        path("&size=1&from=1&q=kind:owl&sort=n:desc&_source=true"),
        format!("/P-*/_search/template?{SHOWN}"),
        format!("/P-none/_search/template?ignore_unavailable=true&{SHOWN}"),
        format!("/P-none/_search/template?{SHOWN}"),
        "/P-animals/_search/template?filter_path=hits.total".to_owned(),
    ];
    let stored = Some(json!({"id": "P-kind", "params": params}));
    let shown = answers(
        &prefix,
        &[
            ("POST", &paths[0], stored.clone()),
            ("GET", &paths[0], inline(json!(BY_KIND))),
            ("POST", &paths[1], stored.clone()),
            ("POST", &paths[2], stored.clone()),
            ("POST", &paths[3], stored.clone()),
            ("POST", &paths[4], stored.clone()),
            ("POST", &paths[5], stored.clone()),
            ("POST", &paths[6], stored),
            (
                "POST",
                &paths[0],
                inline(json!({
                    "size": 0,
                    "aggs": {"{{kind}}": {"filter": {"term": {"kind": "{{kind}}"}}, "aggs": {"most": {"max": {"field": "n"}}}}},
                })),
            ),
            (
                "POST",
                &paths[0],
                Some(json!({"template": {"size": 0}, "explain": "false", "search_pipeline": null})),
            ),
            ("POST", &paths[0], Some(json!({"inline": "{\"size\": 0} and more"}))),
        ],
    )
    .await;
    clean(&prefix).await;
    assert_json_snapshot!(shown);
}

/// `explain` and `profile` are the request's: those of the template do not count.
#[tokio::test]
async fn a_template_does_not_explain() {
    let prefix = animals().await;
    let path = format!("/{prefix}-animals/_search/template");
    let source =
        json!({"size": 1, "query": {"term": {"kind": "fox"}}, "explain": true, "profile": true});
    let mut shown = Vec::new();
    for asked in [false, true] {
        let body = json!({"source": source, "explain": asked, "profile": asked}).to_string();
        let answer = ok("POST", &path, Some(&body)).await;
        shown.push((
            answer["hits"]["hits"][0]["_explanation"]["description"].clone(),
            answer["profile"]["shards"][0]["searches"][0]["query"][0]["type"].clone(),
        ));
    }
    clean(&prefix).await;
    assert_eq!(shown[0], (Value::Null, Value::Null));
    assert!(
        shown[1].0.is_string() && shown[1].1.is_string(),
        "{shown:?}"
    );
}

#[tokio::test]
async fn templates_that_are_refused() {
    let prefix = animals().await;
    let source = |source: &str| Some(json!({"source": source}));
    let search = "/P-animals/_search/template";
    let shown = answers(
        &prefix,
        &[
            ("POST", search, None),
            ("POST", search, Some(json!({}))),
            ("POST", search, Some(json!({"params": {"a": 1}}))),
            ("POST", search, Some(json!({"id": ""}))),
            ("POST", search, Some(json!([1]))),
            ("POST", search, Some(json!({"foo": 1}))),
            ("POST", search, Some(json!({"source": [1]}))),
            ("POST", search, Some(json!({"template": 3}))),
            ("POST", search, Some(json!({"id": 3}))),
            ("POST", search, Some(json!({"params": [1], "source": "x"}))),
            ("POST", search, Some(json!({"explain": "x", "source": "x"}))),
            (
                "POST",
                search,
                Some(json!({"profile": null, "source": "x"})),
            ),
            ("POST", search, Some(json!({"search_pipeline": 5}))),
            (
                "POST",
                search,
                Some(json!({"source": {}, "search_pipeline": "P-none"})),
            ),
            ("POST", search, Some(json!({"id": "P-none"}))),
            ("POST", search, Some(json!({"id": "P-open"}))),
            ("POST", search, source("{{! nothing }}")),
            ("POST", search, source("[1]")),
            ("POST", search, source("{\"size\": -3}")),
            ("POST", search, source("{\"foo\": 1}")),
            ("POST", "/P-animals/_search/template?foo=1", source("[1]")),
            ("POST", "/_render/template", Some(json!({}))),
            ("POST", "/_render/template", source("{{>p}}")),
            ("POST", "/_render/template/P-kind", None),
            ("POST", "/_render/template/P-none", Some(json!({}))),
            ("POST", "/_render/template?foo=1", source("[1]")),
            (
                "POST",
                "/_render/template",
                Some(json!({"source": "{{l.7}}", "params": {"l": [1]}})),
            ),
        ],
    )
    .await;
    clean(&prefix).await;
    assert_json_snapshot!(shown);
}

/// What `source` renders to, which here is JSON.
async fn rendered(source: &str, params: &Value) -> Value {
    let body = json!({"source": source, "params": params}).to_string();
    let answer = ok("POST", "/_render/template", Some(&body)).await;
    answer["template_output"].clone()
}

#[tokio::test]
async fn values_render_as_text_and_as_json() {
    let params = json!({
        "s": "a \"q\" \n é</", "n": 5, "f": 1.50, "e": 1e10, "t": true, "no": false, "nul": null, "es": "",
        "l": [1, "b", {"x": 2}], "el": [], "o": {"zoo": {"b": "deep"}, "x": "in", "k": [7, 8]}, "eo": {}, "u": "a b&c=é/+",
        "many": {"key1": 1, "key2": 2, "key3": 3, "key4": 4, "key5": 5, "key6": 6, "key7": 7, "key8": 8, "key9": 9,
            "key10": 10, "key11": 11, "key12": 12, "key13": 13},
    });
    let texts = [
        "{{s}}",
        "{{n}} {{f}} {{e}} {{t}} {{no}}",
        "[{{nul}}{{es}}{{missing}}]",
        "{{l}} {{el}}",
        "{{o}} {{eo}}",
        "{{many}}",
        "{{o.zoo.b}} {{l.1}} {{l.2.x}} {{l.size}} {{s.length}}",
        "{{#l}}<{{.}}>{{/l}}",
        "{{#o}}{{x}}{{n}}{{zoo.b}}{{/o}}",
        "{{^no}}a{{/no}}{{^el}}b{{/el}}{{^es}}c{{/es}}{{^nul}}d{{/nul}}{{^eo}}e{{/eo}}{{^n}}f{{/n}}",
        "{{#join}}l{{/join}}",
        "{{#join delimiter='||'}}l{{/join delimiter='||'}}",
        "{{#join}}n{{/join}}",
        "{{#url}}{{{u}}}{{/url}}",
        "{{! note }}{{=<% %>=}}<%n%> {{n}}<%={{ }}=%>",
    ];
    let named: Vec<String> = texts
        .iter()
        .enumerate()
        .map(|(at, text)| format!("\"{at}\": \"{text}\""))
        .collect();
    let json = "[{{#toJson}}l{{/toJson}}, {{#toJson}}o{{/toJson}}, {{#toJson}}f{{/toJson}}, {{#toJson}}el{{/toJson}}]";
    let source = format!("{{{}, \"json\": {json}}}", named.join(", "));
    let answer = rendered(&source, &params).await;
    let shown: Vec<Value> = texts
        .iter()
        .enumerate()
        .map(|(at, text)| json!([text, answer[at.to_string()]]))
        .collect();
    assert_json_snapshot!(json!({"texts": shown, "json": answer["json"]}));
}

#[tokio::test]
async fn a_part_is_there_on_a_condition() {
    let source =
        "{\n  {{#few}}\n  \"size\": 1\n  {{/few}}\n  {{^few}}\n  \"size\": 100\n  {{/few}}\n}\n";
    for (few, size) in [(true, 1), (false, 100)] {
        let answer = rendered(source, &json!({"few": few})).await;
        assert_eq!(answer, json!({"size": size}));
    }
}

#[tokio::test]
async fn several_templates_search_in_one_request() {
    let prefix = animals().await;
    let index = format!("{prefix}-animals");
    let of =
        |kind: &str| json!({"id": format!("{prefix}-kind"), "params": {"kind": kind, "size": 1}});
    let lines = [
        json!({}),
        of("fox"),
        json!({}),
        json!({"id": format!("{prefix}-none")}),
        json!({"index": index}),
        of("owl"),
        json!({}),
        json!({"id": format!("{prefix}-open")}),
        json!({"index": format!("{prefix}-none")}),
        of("owl"),
        json!({}),
        json!({"source": "{\"foo\": 1}"}),
    ];
    let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
    let body = lines.join("\n") + "\n";
    let answer = ok("POST", &format!("/{index}/_msearch/template"), Some(&body)).await;
    let shown: Vec<Value> = answer["responses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|answer| match answer["hits"]["hits"][0]["_id"].as_str() {
            Some(first) => json!([answer["status"], answer["hits"]["total"], first]),
            None => json!([answer["status"], refusal(answer)]),
        })
        .collect();
    clean(&prefix).await;
    let shown = serde_json::to_string(&shown).unwrap().replace(&prefix, "P");
    assert_json_snapshot!(serde_json::from_str::<Value>(&shown).unwrap());
}

#[tokio::test]
async fn several_templates_that_are_refused_together() {
    let mut shown = Vec::new();
    for lines in [
        "{}\n{}\n",
        "{}\n{\"params\": {}}\n",
        "{}\n{\"foo\": 1}\n",
        "{}\n{\"id\": \"\"}\n",
        "{}\n{\"id\": \"no-such-script\"}\n",
        "{}\n{\"source\": \"[1]\"}",
        "{\"foo\": 1}\n{\"source\": \"{}\"}\n",
    ] {
        let (status, answer) = call("POST", "/_msearch/template", Some(lines)).await;
        shown.push(json!([lines, format!("{status} {}", refusal(&answer))]));
    }
    let (status, answer) = call("POST", "/_msearch/template", None).await;
    shown.push(json!([null, format!("{status} {}", refusal(&answer))]));
    assert_json_snapshot!(shown);
}

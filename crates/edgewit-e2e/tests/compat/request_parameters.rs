//! URL parameters that every request or a whole family of them takes (ADR 0419): `human`, `format`, those of the `_cat`
//! tables, of changes to an index and of the requests by query.

use edgewit_e2e::{base_url, client};
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    ppl_rows::put_docs,
};

/// A new index with `body`.
async fn index_with(prefix: &str, body: &Value) -> String {
    let name = unique_name(prefix);
    assert_eq!(put_index(&name, Some(body)).await.status(), StatusCode::OK);
    name
}

/// The status and the body of a request that fails.
async fn refused(method: &str, path: &str, body: Option<&str>) -> (StatusCode, Value) {
    let (status, answer) = call(method, path, body).await;
    assert!(
        status.is_client_error(),
        "{method} {path} -> {status} {answer}"
    );
    (status, answer)
}

/// The type and the text of the answer to `path`, asked with the header `accept`.
async fn text(path: &str, accept: &str) -> (String, String) {
    let request = client().get(format!("{}{path}", base_url()));
    let response = request.header("accept", accept).send().await;
    let response = response.unwrap_or_else(|error| panic!("{path}: {error}"));
    let kind = response.headers().get("content-type");
    let kind = kind.and_then(|kind| kind.to_str().ok()).unwrap_or_default();
    (kind.to_owned(), response.text().await.unwrap_or_default())
}

/// The names in `answer`, at any depth, whose value is a text beside a number of the same name.
fn readable(answer: &Value, found: &mut Vec<String>) {
    match answer {
        Value::Array(parts) => parts.iter().for_each(|part| readable(part, found)),
        Value::Object(parts) => {
            for (name, part) in parts {
                let raw = parts.keys().any(|raw| {
                    raw.strip_prefix(name.as_str())
                        .is_some_and(|rest| rest.starts_with('_'))
                });
                if part.is_string() && raw {
                    found.push(name.clone());
                }
                readable(part, found);
            }
        }
        _ => {}
    }
}

#[rstest]
#[case::health("/_cluster/health/{index}", &["active_shards_percent", "task_max_waiting_in_queue"])]
#[case::store("/{index}/_stats/store?filter_path=_all.primaries.store", &["reserved", "size"])]
#[case::upgrade("/{index}/_upgrade?filter_path=size*", &["size", "size_to_upgrade", "size_to_upgrade_ancient"])]
#[tokio::test]
async fn human_adds_what_a_person_reads(#[case] path: &str, #[case] expected: &[&str]) {
    let index = index_with("human", &json!({})).await;
    let path = path.replace("{index}", &index);
    let and = if path.contains('?') { '&' } else { '?' };

    let mut names = Vec::new();
    readable(
        &ok("GET", &format!("{path}{and}human"), None).await,
        &mut names,
    );
    names.sort();
    names.dedup();
    let mut plain = Vec::new();
    readable(
        &ok("GET", &format!("{path}{and}human=false"), None).await,
        &mut plain,
    );
    let wrong = refused("GET", &format!("{path}{and}human=x"), None).await;

    delete_index_quietly(&index).await;
    assert_eq!(names, expected);
    assert_eq!(plain, [] as [String; 0]);
    let reason = "Failed to parse value [x] as only [true] or [false] are allowed.";
    assert_eq!(wrong.1["error"]["reason"], reason);
}

#[tokio::test]
async fn an_index_says_its_versions_and_defaults_when_asked() {
    let index = index_with(
        "human-settings",
        &json!({"settings": {"index.priority": 5}}),
    )
    .await;

    let human = ok("GET", &format!("/{index}?human"), None).await;
    let human = &human[&index]["settings"]["index"];
    let flat = ok("GET", &format!("/{index}?flat_settings=true"), None).await;
    let all = ok(
        "GET",
        &format!("/{index}?include_defaults=true&flat_settings"),
        None,
    )
    .await;
    let (head, _) = call(
        "HEAD",
        &format!("/{index}?flat_settings&include_defaults"),
        None,
    )
    .await;

    delete_index_quietly(&index).await;
    assert_eq!(human["version"]["created_string"], "3.10.1");
    let date = human["creation_date_string"].as_str().unwrap_or_default();
    assert!(date.starts_with("20") && date.ends_with('Z'), "{date}");
    assert_eq!(flat[&index]["settings"]["index.priority"], "5");
    assert_eq!(all[&index]["settings"]["index.priority"], "5");
    assert_eq!(all[&index]["defaults"]["index.max_result_window"], "10000");
    assert_eq!(head.as_u16(), 200);
}

#[rstest]
#[case::unknown("bogus=1")]
#[case::no_boolean("pretty=maybe")]
#[tokio::test]
async fn a_bad_parameter_is_refused_without_a_body(#[case] parameter: &str) {
    let index = index_with("head", &json!({})).await;
    let (head, _) = call("HEAD", &format!("/{index}?{parameter}"), None).await;
    delete_index_quietly(&index).await;
    assert_eq!(head.as_u16(), 400);
}

#[rstest]
#[case::parameter("&format=yaml", "*/*")]
#[case::in_capitals("&format=YAML", "*/*")]
#[case::header("", "application/yaml")]
#[tokio::test]
async fn answers_come_in_yaml(#[case] format: &str, #[case] accept: &str) {
    let index = unique_name("yaml");
    put_docs(
        &index,
        &json!({}),
        &[json!({"a": [1, 2], "b": [{"b": "x: y"}], "c": {}})],
    )
    .await;
    let at = |path: &str| format!("{}{format}", path.replace("{index}", &index));

    let source = text(
        &at("/{index}/_search?filter_path=**._source,**.relation"),
        accept,
    )
    .await;
    let table = text(&at("/_cat/indices/{index}?h=docs.count"), accept).await;
    let missing = text(&at("/{index}/_doc/none?filter_path=found"), accept).await;

    delete_index_quietly(&index).await;
    let yaml = |text: &str| ("application/yaml".to_owned(), text.to_owned());
    let (kind, source) = source;
    assert_eq!(kind, "application/yaml");
    assert!(
        source.contains(
            "_source:\n      a:\n      - 1\n      - 2\n      b:\n      - b: \"x: y\"\n      c: {}\n"
        ),
        "{source}"
    );
    assert!(source.contains("\n    relation: \"eq\"\n"), "{source}");
    assert_eq!(table, yaml("---\n- docs.count: \"1\"\n"));
    assert_eq!(missing, yaml("---\nfound: false\n"));
}

#[tokio::test]
async fn a_table_is_cut_and_shaped() {
    let indices: Vec<String> = (0..3)
        .map(|at| unique_name(&format!("table-{at}")))
        .collect();
    for (at, index) in indices.iter().enumerate() {
        let replicas = usize::from(at == 1);
        put_index(
            index,
            Some(&json!({"settings": {"number_of_replicas": replicas}})),
        )
        .await;
    }
    let list = indices.join(",");
    let rows = |query: &str| {
        let path = format!("/_cat/indices/{list}?{query}&s=index");
        async move { text(&path, "*/*").await.1 }
    };

    let limited = rows("h=index&limit=2").await;
    let unknown = rows("v&h=index,no.such,pri&limit=1").await;
    let healthy = rows("h=index&health=GREEN").await;
    let shaped = rows("h=pri&bytes=x&time=x&timeout=x&pri=x&format=x&local=true&limit=1").await;
    let day = text("/_cat/health?v&ts=false", "*/*").await.1;
    let mut wrong = Vec::new();
    for query in [
        "limit=0",
        "limit=x",
        "health=blue",
        "local=x",
        "include_unloaded_segments=x",
    ] {
        let (status, body) = refused("GET", &format!("/_cat/indices/{list}?{query}"), None).await;
        wrong.push(json!([
            query,
            status.as_u16(),
            body["error"]["type"],
            body["error"]["reason"]
        ]));
    }

    for index in &indices {
        delete_index_quietly(index).await;
    }
    let [first, second, third] = indices.as_slice() else {
        unreachable!("three indices")
    };
    assert_eq!(limited, format!("{first}\n{second}\n"));
    let width = first.len();
    assert_eq!(unknown, format!("{:<width$} pri\n{first}   1\n", "index"));
    assert_eq!(healthy, format!("{first}\n{third}\n"));
    assert_eq!(shaped, "1\n");
    assert!(day.starts_with("cluster "), "{day}");
    assert_eq!(
        Value::from(wrong),
        json!([
            [
                "limit=0",
                400,
                "parse_exception",
                "Invalid value for 'limit' [0]. Must be a positive integer"
            ],
            [
                "limit=x",
                400,
                "illegal_argument_exception",
                "Failed to parse int parameter [limit] with value [x]"
            ],
            [
                "health=blue",
                400,
                "illegal_argument_exception",
                "unknown cluster health status [blue]"
            ],
            [
                "local=x",
                400,
                "illegal_argument_exception",
                "Failed to parse value [x] as only [true] or [false] are allowed."
            ],
            [
                "include_unloaded_segments=x",
                400,
                "illegal_argument_exception",
                "Failed to parse value [x] as only [true] or [false] are allowed."
            ]
        ])
    );
}

#[tokio::test]
async fn a_change_can_keep_the_settings_that_are_there() {
    let settings = json!({"settings": {"index.priority": 5, "number_of_replicas": 0}});
    let index = index_with("preserve", &settings).await;
    let change =
        json!({"index": {"priority": 7, "number_of_replicas": 2, "refresh_interval": "7s"}})
            .to_string();
    let shown = || async {
        let path = format!("/{index}/_settings?flat_settings");
        let settings = &ok("GET", &path, None).await[&index]["settings"];
        ["priority", "number_of_replicas", "refresh_interval"].map(|name| {
            settings[format!("index.{name}")]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
    };

    let path = format!("/{index}/_settings");
    let done = ok(
        "PUT",
        &format!("{path}?preserve_existing=true&timeout=5s&flat_settings"),
        Some(&change),
    )
    .await;
    let kept = shown().await;
    ok(
        "PUT",
        &format!("{path}?preserve_existing=false"),
        Some(&change),
    )
    .await;
    let replaced = shown().await;
    let (_, wrong) = refused("PUT", &format!("{path}?timeout=x"), Some(&change)).await;

    delete_index_quietly(&index).await;
    assert_eq!(done, json!({"acknowledged": true}));
    assert_eq!(kept, ["5", "0", "7s"]);
    assert_eq!(replaced, ["7", "2", "7s"]);
    let reason = "failed to parse setting [timeout] with value [x] as a time value: unit is missing or unrecognized";
    assert_eq!(wrong["error"]["reason"], reason);
}

#[tokio::test]
async fn a_mapping_can_change_the_write_index_alone() {
    let (old, new, alias) = (
        unique_name("write-old"),
        unique_name("write-new"),
        unique_name("write"),
    );
    for (index, is_write) in [(&old, false), (&new, true)] {
        let body = json!({"aliases": {alias.as_str(): {"is_write_index": is_write}, format!("{alias}-r"): {}}});
        put_index(index, Some(&body)).await;
    }
    let mapping = json!({"properties": {"n": {"type": "long"}}}).to_string();

    let path = format!("/{alias}/_mapping?write_index_only=true&timeout=5s");
    let done = ok("PUT", &path, Some(&mapping)).await;
    let shown = ok("GET", &format!("/{alias}/_mapping"), None).await;
    let mut wrong = Vec::new();
    for name in [format!("{alias}-r"), format!("{old},{alias}-r")] {
        let path = format!("/{name}/_mapping?write_index_only");
        let (status, body) = refused("PUT", &path, Some(&mapping)).await;
        let reason = body["error"]["reason"]
            .as_str()
            .unwrap_or_default()
            .replace(&alias, "ALIAS");
        wrong.push((status.as_u16(), reason));
    }

    for index in [&old, &new] {
        delete_index_quietly(index).await;
    }
    assert_eq!(done, json!({"acknowledged": true}));
    assert_eq!(shown[&old]["mappings"], json!({}));
    assert_eq!(shown[&new]["mappings"]["properties"]["n"]["type"], "long");
    let reason = "no write index is defined for alias [ALIAS-r]. The write index may be explicitly disabled using \
                  is_write_index=false or the alias points to multiple indices without one being designated as a \
                  write index";
    assert_eq!(wrong, [(400, reason.to_owned()), (400, reason.to_owned())]);
}

#[tokio::test]
async fn a_request_by_query_takes_the_parameters_of_a_search() {
    let index = unique_name("by-query");
    let docs: Vec<Value> = (0..6)
        .map(|n| json!({"n": n, "k": if n < 4 { "a" } else { "b" }}))
        .collect();
    let mapping =
        json!({"mappings": {"properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}}});
    put_docs(&index, &mapping, &docs).await;
    let ask = |path: String, body: Option<&'static str>| async move {
        let (status, body) = call("POST", &path, body).await;
        json!([
            status.as_u16(),
            body["total"],
            body["deleted"],
            body["updated"],
            body["error"]["reason"]
        ])
    };
    let all = Some(r#"{"query": {"match_all": {}}}"#);

    let answers = [
        ask(format!("/{index}/_update_by_query?q=k:b&refresh"), None).await,
        ask(
            format!("/{index}/_update_by_query?q=5&df=n&refresh&_source=k&version=true"),
            None,
        )
        .await,
        ask(format!("/{index}/_delete_by_query?size=1&max_docs=2"), all).await,
        ask(
            format!("/{index}/_delete_by_query?size=2&refresh&request_cache=false&stats=a"),
            all,
        )
        .await,
        ask(
            format!("/{index}/_delete_by_query?from=1&request_cache=true"),
            all,
        )
        .await,
        ask(format!("/{index}/_delete_by_query?from=0"), all).await,
        ask(
            format!("/{index}/_delete_by_query?q=n:zz&lenient=true"),
            all,
        )
        .await,
        ask(
            format!("/{index},{index}-none/_delete_by_query?ignore_unavailable=true&refresh"),
            all,
        )
        .await,
        ask(
            format!("/{index}-none*/_delete_by_query?allow_no_indices=false"),
            all,
        )
        .await,
        ask(format!("/{index}/_delete_by_query?request_cache=x"), all).await,
        ask(format!("/{index}/_delete_by_query?search_type=x"), all).await,
        ask(format!("/{index}/_delete_by_query?df=n"), all).await,
        ask(
            format!("/{index}/_delete_by_query?search_type=query_and_fetch"),
            all,
        )
        .await,
    ];

    delete_index_quietly(&index).await;
    let none = Value::Null;
    assert_eq!(
        json!(answers).to_string().replace(&index, "INDEX"),
        json!([
            [200, 2, 0, 2, none],
            [200, 1, 0, 1, none],
            [400, none, none, none, "[max_docs] set to two different values [1] and [2]"],
            [200, 2, 2, none, none],
            [400, none, none, none, "Validation Failed: 1: using [from] is not allowed in a scroll context;2: \
              [request_cache] cannot be used in a scroll context;3: from is not supported in this context;"],
            [400, none, none, none, "Validation Failed: 1: from is not supported in this context;"],
            [200, 0, 0, none, none],
            [200, 4, 4, none, none],
            [404, none, none, none, "no such index [INDEX-none*]"],
            [400, none, none, none, "Failed to parse value [x] as only [true] or [false] are allowed."],
            [400, none, none, none, "No search type for [x]"],
            [400, none, none, none, "request [/INDEX/_delete_by_query] contains unrecognized parameter: [df]"],
            [400, none, none, none, "Unsupported search type [query_and_fetch]"]
        ])
        .to_string()
    );
}

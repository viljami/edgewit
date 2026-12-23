//! `index.hidden` and `expand_wildcards`, as OpenSearch 3.10.1 answers them: a wildcard skips hidden indices, unless
//! the request asks for them.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use std::collections::BTreeSet;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{changing_cluster, delete_index_quietly, get_index, put_index, unique_name},
};

const NOT_A_BOOLEAN: &str = "Failed to parse value [yes] as only [true] or [false] are allowed.";
const GLOBAL: &str = "global composable templates may not specify the setting index.hidden";

/// Three indices of one test, each with a document: `<id>-seen`, the hidden `<id>-hid` with the alias `via-<id>`, and
/// the hidden `.<id>-dot`.
struct Indices {
    id: String,
}

impl Indices {
    async fn create() -> Self {
        let id = unique_name("hidden");
        let body = |hidden: bool, aliases: Value| {
            json!({
                "settings": {"index.number_of_replicas": 0, "index.hidden": hidden},
                "mappings": {"properties": {"n": {"type": "integer"}}},
                "aliases": aliases,
            })
        };
        let alias = json!({format!("via-{id}"): {}});
        for (name, body) in [
            (format!("{id}-seen"), body(false, json!({}))),
            (format!("{id}-hid"), body(true, alias)),
            (format!(".{id}-dot"), body(true, json!({}))),
        ] {
            assert_eq!(put_index(&name, Some(&body)).await.status(), 200, "{name}");
            let path = format!("/{name}/_doc/1?refresh=true");
            let (status, answer) = call("PUT", &path, Some(r#"{"n":1}"#)).await;
            assert_eq!(status, 201, "{answer}");
        }
        Self { id }
    }

    /// `text` with `ID` replaced by this test's id.
    fn named(&self, text: &str) -> String {
        text.replace("ID", &self.id)
    }

    /// Those of `names` that belong to this test, shortened to `seen`, `hid` and `dot`.
    fn own(&self, names: impl IntoIterator<Item = String>) -> Vec<String> {
        let own: BTreeSet<String> = names
            .into_iter()
            .filter(|name| name.contains(&self.id))
            .filter_map(|name| name.rsplit('-').next().map(str::to_owned))
            .collect();
        own.into_iter().collect()
    }

    async fn delete(self) {
        for name in ["ID-seen", "ID-hid", ".ID-dot"] {
            delete_index_quietly(&self.named(name)).await;
        }
    }
}

fn keys(value: &Value) -> Vec<String> {
    value
        .as_object()
        .map(|map| map.keys().cloned().collect())
        .unwrap_or_default()
}

/// The strings at `field` of each object in the array `value`.
fn column(value: &Value, field: &str) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item[field].as_str().map(str::to_owned))
        .collect()
}

/// Which indices an expression reaches in a search.
#[rstest]
#[case::a_wildcard_skips_hidden("ID-*", "", &["seen"])]
#[case::a_name("ID-hid", "", &["hid"])]
#[case::a_name_beside_a_wildcard("ID-*,ID-hid", "", &["hid", "seen"])]
#[case::an_alias("via-ID", "", &["hid"])]
#[case::a_wildcard_matching_an_alias("via-ID*", "", &["hid"])]
#[case::a_dot_wildcard_reaches_dot_indices(".ID*", "", &["dot"])]
#[case::both_wildcards("ID-*,.ID*", "", &["dot", "seen"])]
#[case::a_leading_star_is_no_dot("*ID-*", "", &["seen"])]
#[case::open("ID-*", "expand_wildcards=open", &["seen"])]
#[case::open_and_closed("ID-*", "expand_wildcards=open,closed", &["seen"])]
#[case::open_and_hidden("ID-*", "expand_wildcards=open,hidden", &["hid", "seen"])]
#[case::hidden_and_open("ID-*", "expand_wildcards=hidden,open", &["hid", "seen"])]
#[case::all("ID-*", "expand_wildcards=all", &["hid", "seen"])]
#[case::none_takes_back_what_is_before_it("ID-*", "expand_wildcards=all,none,open", &["seen"])]
#[case::all_of_a_leading_star("*ID-*", "expand_wildcards=all", &["dot", "hid", "seen"])]
#[tokio::test]
async fn a_search_reaches(#[case] expr: &str, #[case] query: &str, #[case] expected: &[&str]) {
    let indices = Indices::create().await;

    let path = indices.named(&format!("/{expr}/_search?{query}"));
    let answer = ok("GET", &path, None).await;

    let found = indices.own(column(&answer["hits"]["hits"], "_index"));
    assert_eq!(found, expected, "{path} -> {answer}");
    indices.delete().await;
}

/// Where an API's answer names the indices.
#[derive(Clone, Copy)]
enum Names {
    /// The keys of the object at this JSON pointer.
    Keys(&'static str),
    /// This field of each object in the array at this JSON pointer.
    Column(&'static str, &'static str),
}

impl Names {
    fn of(self, answer: &Value) -> Vec<String> {
        let at = |pointer: &str| answer.pointer(pointer).cloned().unwrap_or(Value::Null);
        match self {
            Self::Keys(pointer) => keys(&at(pointer)),
            Self::Column(pointer, field) => column(&at(pointer), field),
        }
    }
}

/// Which indices each API shows. Some show hidden indices for a wildcard without being asked.
#[rstest]
#[case::get("/ID-*", Names::Keys(""), &["seen"])]
#[case::get_all("/ID-*?expand_wildcards=all", Names::Keys(""), &["hid", "seen"])]
#[case::mapping("/ID-*/_mapping", Names::Keys(""), &["seen"])]
#[case::mapping_all("/ID-*/_mapping?expand_wildcards=all", Names::Keys(""), &["hid", "seen"])]
#[case::every_mapping("/_mapping", Names::Keys(""), &["seen"])]
#[case::every_mapping_all("/_mapping?expand_wildcards=all", Names::Keys(""), &["dot", "hid", "seen"])]
#[case::settings("/ID-*/_settings", Names::Keys(""), &["seen"])]
#[case::settings_all("/ID-*/_settings?expand_wildcards=all", Names::Keys(""), &["hid", "seen"])]
#[case::every_setting_all("/_settings?expand_wildcards=all", Names::Keys(""), &["dot", "hid", "seen"])]
#[case::stats("/ID-*/_stats", Names::Keys("/indices"), &["seen"])]
#[case::stats_all("/ID-*/_stats?expand_wildcards=all", Names::Keys("/indices"), &["hid", "seen"])]
#[case::one_stat_all("/ID-*/_stats/docs?expand_wildcards=all", Names::Keys("/indices"), &["hid", "seen"])]
#[case::every_stat_all("/_stats/docs?expand_wildcards=all&ignore_unavailable=true", Names::Keys("/indices"), &["dot", "hid", "seen"])]
#[case::recovery("/ID-*/_recovery", Names::Keys(""), &["seen"])]
#[case::recovery_all("/ID-*/_recovery?expand_wildcards=all", Names::Keys(""), &["hid", "seen"])]
#[case::resolve("/_resolve/index/ID-*", Names::Column("/indices", "name"), &["seen"])]
#[case::resolve_all("/_resolve/index/ID-*?expand_wildcards=all", Names::Column("/indices", "name"), &["hid", "seen"])]
#[case::state("/_cluster/state/metadata/ID-*", Names::Keys("/metadata/indices"), &["seen"])]
#[case::state_all("/_cluster/state/metadata/ID-*?expand_wildcards=all", Names::Keys("/metadata/indices"), &["hid", "seen"])]
#[case::the_whole_state("/_cluster/state/metadata", Names::Keys("/metadata/indices"), &["dot", "hid", "seen"])]
#[case::cat_indices("/_cat/indices/ID-*?format=json", Names::Column("", "index"), &["seen"])]
#[case::cat_indices_all("/_cat/indices/ID-*?format=json&expand_wildcards=all", Names::Column("", "index"), &["hid", "seen"])]
#[case::cat_every_index("/_cat/indices?format=json", Names::Column("", "index"), &["seen"])]
#[case::cat_every_index_all("/_cat/indices?format=json&expand_wildcards=all", Names::Column("", "index"), &["dot", "hid", "seen"])]
#[case::cat_segments("/_cat/segments/ID-*?format=json", Names::Column("", "index"), &["seen"])]
#[case::cat_shards("/_cat/shards/ID-*?format=json", Names::Column("", "index"), &["seen"])]
#[case::cat_every_shard_shows_hidden("/_cat/shards?format=json", Names::Column("", "index"), &["dot", "hid", "seen"])]
#[case::aliases_show_hidden("/ID-*/_alias", Names::Keys(""), &["hid", "seen"])]
#[case::every_alias_shows_hidden("/_alias", Names::Keys(""), &["dot", "hid", "seen"])]
#[case::health_shows_hidden("/_cluster/health/ID-*?level=indices", Names::Keys("/indices"), &["hid", "seen"])]
#[case::health_open("/_cluster/health/ID-*?level=indices&expand_wildcards=open", Names::Keys("/indices"), &["seen"])]
#[case::all_health_shows_hidden("/_cluster/health?level=indices", Names::Keys("/indices"), &["dot", "hid", "seen"])]
#[tokio::test]
async fn an_api_shows(#[case] path: &str, #[case] names: Names, #[case] expected: &[&str]) {
    let indices = Indices::create().await;

    let path = indices.named(path);
    let answer = ok("GET", &path, None).await;

    assert_eq!(indices.own(names.of(&answer)), expected, "{path}");
    indices.delete().await;
}

/// `_field_caps` leaves out a field that only hidden indices have.
#[rstest]
#[case::by_default("", &["seen"])]
#[case::asked_for("&expand_wildcards=all", &["hid", "seen"])]
#[tokio::test]
async fn field_caps_cover(#[case] query: &str, #[case] expected: &[&str]) {
    let indices = Indices::create().await;

    let path = indices.named(&format!("/ID-*/_field_caps?fields=n{query}"));
    let answer = ok("GET", &path, None).await;

    let found = answer["indices"].as_array().unwrap().iter();
    let found = indices.own(found.filter_map(|name| name.as_str().map(str::to_owned)));
    assert_eq!(found, expected, "{answer}");
    indices.delete().await;
}

/// Each search of a `_msearch` names its own `expand_wildcards`.
#[tokio::test]
async fn an_msearch_header_expands_wildcards() {
    let indices = Indices::create().await;

    let body = indices.named(concat!(
        "{\"index\":\"ID-*\"}\n{}\n",
        "{\"index\":\"ID-*\",\"expand_wildcards\":\"all\"}\n{}\n",
        "{\"index\":[\"ID-*\"],\"expand_wildcards\":[\"open\",\"hidden\"]}\n{}\n",
    ));
    let answer = ok("POST", "/_msearch", Some(&body)).await;

    let found: Vec<Vec<String>> = answer["responses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| indices.own(column(&one["hits"]["hits"], "_index")))
        .collect();
    assert_eq!(
        found,
        [vec!["seen"], vec!["hid", "seen"], vec!["hid", "seen"]],
        "{answer}"
    );
    indices.delete().await;
}

/// A change through a wildcard leaves hidden indices alone unless it asks for them.
#[rstest]
#[case::by_default("", Some(1), None)]
#[case::asked_for("?expand_wildcards=all", Some(1), Some(1))]
#[tokio::test]
async fn a_settings_change_covers(
    #[case] query: &str,
    #[case] seen: Option<u32>,
    #[case] hidden: Option<u32>,
) {
    let indices = Indices::create().await;

    let path = indices.named(&format!("/ID-*/_settings{query}"));
    ok("PUT", &path, Some(r#"{"index.priority":1}"#)).await;

    let mut found = Vec::new();
    for name in ["ID-seen", "ID-hid"] {
        let index = get_index(&indices.named(name)).await;
        let priority = &index["settings"]["index"]["priority"];
        found.push(priority.as_str().map(str::to_owned));
    }
    let text = |value: Option<u32>| value.map(|value| value.to_string());
    assert_eq!(found, [text(seen), text(hidden)]);
    indices.delete().await;
}

/// How many of the two indices' documents a request takes.
#[rstest]
#[case::count("/ID-*/_count", "count", 1)]
#[case::count_all("/ID-*/_count?expand_wildcards=all", "count", 2)]
#[case::update("/ID-*/_update_by_query", "total", 1)]
#[case::update_all("/ID-*/_update_by_query?expand_wildcards=all", "total", 2)]
#[tokio::test]
async fn a_request_covers(#[case] path: &str, #[case] field: &str, #[case] expected: u64) {
    let indices = Indices::create().await;

    let answer = ok("POST", &indices.named(path), None).await;

    assert_eq!(answer[field], expected, "{answer}");
    indices.delete().await;
}

/// Where the parameter is unknown, the refusal names the path as it was sent.
#[tokio::test]
async fn an_api_without_wildcards_refuses_the_parameter() {
    let index = unique_name("hidden");
    let refusal = refused(
        "GET",
        &format!("/{index}*/_doc/1?expand_wildcards=all"),
        None,
    )
    .await;
    assert_eq!(
        refusal,
        (
            400,
            "illegal_argument_exception".to_owned(),
            format!(
                "request [/{index}*/_doc/1] contains unrecognized parameter: [expand_wildcards]"
            )
        )
    );
}

#[rstest]
#[case::by_default("", &["dot", "hid"])]
#[case::asked_for("?expand_wildcards=all", &["dot"])]
#[tokio::test]
async fn a_delete_leaves(#[case] query: &str, #[case] expected: &[&str]) {
    let indices = Indices::create().await;

    let changing = changing_cluster().await;
    let path = indices.named(&format!("/ID-*{query}"));
    ok("DELETE", &path, None).await;
    drop(changing);

    let path = indices.named("/_resolve/index/*ID*?expand_wildcards=all");
    let left = ok("GET", &path, None).await;
    assert_eq!(indices.own(column(&left["indices"], "name")), expected);
    indices.delete().await;
}

/// `POST /_aliases` skips hidden indices as well.
#[tokio::test]
async fn an_alias_on_a_wildcard_skips_hidden() {
    let indices = Indices::create().await;

    let body = indices.named(r#"{"actions":[{"add":{"index":"ID-*","alias":"new-ID"}}]}"#);
    ok("POST", "/_aliases", Some(&body)).await;

    let answer = ok("GET", &indices.named("/_alias/new-ID"), None).await;
    assert_eq!(indices.own(keys(&answer)), ["seen"]);
    indices.delete().await;
}

/// Every API refuses an unknown state.
#[rstest]
#[case::search("/ID-*/_search?expand_wildcards=bogus")]
#[case::get("/ID-*?expand_wildcards=open,bogus")]
#[case::stats("/ID-*/_stats?expand_wildcards=bogus")]
#[tokio::test]
async fn an_unknown_state_is_refused(#[case] path: &str) {
    let path = path.replace("ID", &unique_name("hidden"));
    assert_eq!(
        refused("GET", &path, None).await,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "No valid expand wildcard value [bogus]".to_owned()
        )
    );
}

/// The setting is dynamic: it shows as sent, and changes what wildcards reach at once.
#[tokio::test]
async fn hiding_and_showing_an_index() {
    let name = unique_name("hidden");
    let settings = format!("/{name}/_settings");
    let wildcard = format!("/{name}*");
    let shown = async || {
        let index = &get_index(&name).await["settings"]["index"]["hidden"];
        let reached = !keys(&ok("GET", &wildcard, None).await).is_empty();
        (index.clone(), reached)
    };
    put_index(&name, None).await;
    let mut seen = vec![shown().await];
    for value in ["true", "false", "\"true\"", "null"] {
        let body = format!("{{\"index\":{{\"hidden\":{value}}}}}");
        ok("PUT", &settings, Some(&body)).await;
        seen.push(shown().await);
    }

    assert_eq!(
        seen,
        [
            (Value::Null, true),
            (json!("true"), false),
            (json!("false"), true),
            (json!("true"), false),
            (Value::Null, true),
        ]
    );
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::creation("")]
#[case::update("/_settings")]
#[tokio::test]
async fn a_value_that_is_no_boolean_is_refused(#[case] path: &str) {
    let name = unique_name("hidden");
    let body = if path.is_empty() {
        r#"{"settings":{"index.hidden":"yes"}}"#
    } else {
        put_index(&name, None).await;
        r#"{"index.hidden":"yes"}"#
    };

    let refusal = refused("PUT", &format!("/{name}{path}"), Some(body)).await;

    let kind = "illegal_argument_exception".to_owned();
    assert_eq!(refusal, (400, kind, NOT_A_BOOLEAN.to_owned()));
    delete_index_quietly(&name).await;
}

/// A template hides the indices it creates.
#[tokio::test]
async fn a_template_hides_its_indices() {
    let name = unique_name("hidden");
    let template = json!({
        "index_patterns": [format!("{name}-*")],
        "priority": 900,
        "template": {"settings": {"index.hidden": true}},
    });
    let path = format!("/_index_template/{name}");
    ok("PUT", &path, Some(&template.to_string())).await;
    let index = format!("{name}-1");
    put_index(&index, None).await;

    let hidden = get_index(&index).await["settings"]["index"]["hidden"].clone();

    ok("DELETE", &path, None).await;
    delete_index_quietly(&index).await;
    assert_eq!(hidden, json!("true"));
}

/// A template that matches every index may not hide them all, neither itself nor through a component.
#[tokio::test]
async fn a_global_template_may_not_hide() {
    let name = unique_name("hidden");
    let hide = json!({"template": {"settings": {"index.hidden": true}}});
    let component = format!("/_component_template/{name}");
    let index = format!("/_index_template/{name}");
    ok("PUT", &component, Some(&hide.to_string())).await;
    let mut itself = hide.clone();
    itself["index_patterns"] = json!(["*"]);
    let composed = json!({"index_patterns": ["*"], "composed_of": [name]});

    let refusals = [
        refused("PUT", &index, Some(&itself.to_string())).await,
        refused("PUT", &index, Some(&composed.to_string())).await,
    ];

    ok("DELETE", &component, None).await;
    assert_eq!(
        refusals,
        [
            (
                400,
                "action_request_validation_exception".to_owned(),
                format!("Validation Failed: 1: {GLOBAL};")
            ),
            (
                400,
                "invalid_index_template_exception".to_owned(),
                format!("index_template [{name}] invalid, cause [{GLOBAL}]")
            ),
        ]
    );
}

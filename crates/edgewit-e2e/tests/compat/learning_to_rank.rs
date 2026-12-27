//! `_ltr`, and the queries `sltr`, `ltr`, `match_explorer` and `term_stat`: models that rank by the scores of features.
//! <https://docs.opensearch.org/3.10/search-plugins/ltr/index/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

mod stores;

/// The model that `RankLib` writes for one tree of `title` at 0.4.
const LAMBDA_MART: &str = "## LambdaMART\n## No. of trees = 1\n\n<ensemble>\n<tree id=\"1\" weight=\"0.5\">\n<split>\n<feature> 1 </feature>\n<threshold> 0.4 </threshold>\n<split pos=\"left\">\n<output> -2.0 </output>\n</split>\n<split pos=\"right\">\n<output> 3.0 </output>\n</split>\n</split>\n</tree>\n</ensemble>\n";

/// A store and an index of films of its own.
struct Films {
    store: String,
    index: String,
}

/// The features `title`, `body` and `both`, which is derived from the two.
fn features() -> Value {
    let words = |field: &str| json!({"match": {field: "{{keywords}}"}});
    json!([
        {"name": "title", "params": ["keywords"], "template": words("title")},
        {"name": "body", "params": ["keywords"], "template": words("body")},
        {"name": "both", "params": ["more"], "template_language": "derived_expression", "template": "title * 2 + ln(1 + body) + more"},
    ])
}

fn tree() -> Value {
    json!([
        {"nodeid": 0, "depth": 0, "split": "title", "split_condition": 0.5, "yes": 1, "no": 2, "missing": 2,
         "children": [{"nodeid": 1, "leaf": 0.25}, {"nodeid": 2, "leaf": 1.5}]},
        {"nodeid": 0, "leaf": -0.125}
    ])
}

impl Films {
    async fn new() -> Self {
        let index = unique_name("ltr-films");
        let body = json!({
            "settings": {"number_of_shards": 1, "number_of_replicas": 0},
            "mappings": {"properties": {"title": {"type": "text"}, "body": {"type": "text"}}}
        });
        assert_eq!(
            put_index(&index, Some(&body)).await.status(),
            StatusCode::OK
        );
        let films = [
            ("rambo first blood", "a soldier returns"),
            ("rambo", "rambo rambo fights on"),
            ("rocky", "a boxer who is no rambo"),
            ("nothing here", "at all"),
        ];
        let lines = films.iter().enumerate().map(|(at, (title, body))| {
            let film = json!({"title": title, "body": body});
            format!("{{\"index\":{{\"_id\":\"{}\"}}}}\n{film}\n", at + 1)
        });
        let lines: String = lines.collect();
        let written = ok(
            "POST",
            &format!("/{index}/_bulk?refresh=true"),
            Some(&lines),
        )
        .await;
        assert_eq!(written["errors"], false, "{written}");
        let films = Self {
            store: unique_name("ltr"),
            index,
        };
        ok("PUT", &films.path(""), None).await;
        let set = json!({"featureset": {"features": features()}}).to_string();
        let (status, made) = call("PUT", &films.path("/_featureset/words"), Some(&set)).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        films
    }

    fn path(&self, of: &str) -> String {
        format!("/_ltr/{}{of}", self.store)
    }

    /// Makes the model `name` with the features.
    async fn model(&self, name: &str, model: &Value) -> (StatusCode, Value) {
        let body = json!({"model": {"name": name, "model": model}}).to_string();
        let path = self.path("/_featureset/words/_createmodel");
        call("POST", &path, Some(&body)).await
    }

    /// An `sltr` query for rambo with `more` parameters.
    fn sltr(&self, more: &Value) -> Value {
        let mut query = json!({"store": self.store, "params": {"keywords": "rambo", "more": 0.5}});
        for (name, value) in more.as_object().expect("parameters") {
            query[name] = value.clone();
        }
        json!({"sltr": query})
    }

    async fn search(&self, body: &Value) -> Value {
        let path = format!("/{}/_search", self.index);
        ok("POST", &path, Some(&body.to_string())).await
    }

    /// The status, and the type and reason of the error of a shard.
    async fn refused(&self, query: &Value) -> (u16, Value, Value) {
        let path = format!("/{}/_search", self.index);
        let body = json!({"query": query}).to_string();
        let (status, answer) = call("POST", &path, Some(&body)).await;
        let why = &answer["error"]["failed_shards"][0]["reason"];
        let why = if why.is_null() { &answer["error"] } else { why };
        let why = if why["caused_by"].is_null() {
            why
        } else {
            &why["caused_by"]
        };
        (status.as_u16(), why["type"].clone(), why["reason"].clone())
    }

    async fn delete(self) {
        delete_index_quietly(&self.index).await;
        ok("DELETE", &self.path(""), None).await;
    }
}

/// The ids of the hits with their scores, rounded.
fn ranked(answer: &Value) -> Value {
    let hits = answer["hits"]["hits"].as_array().expect("hits");
    let hits = hits.iter().map(|hit| {
        let score = hit["_score"].as_f64().expect("a score");
        json!([hit["_id"], (score * 1e4).round() / 1e4])
    });
    hits.collect()
}

#[rstest]
#[case::linear("linear", json!({"type": "model/linear", "definition": {"title": 1.5, "body": 2, "both": -0.25}}))]
#[case::linear_on_another_scale("linear_on_another_scale", json!({
    "type": "model/linear", "definition": {"title": 1, "body": 1},
    "feature_normalizers": {
        "title": {"standard": {"mean": 1, "standard_deviation": 2}}, "body": {"min_max": {"minimum": 0, "maximum": 2}}
    }
}))]
#[case::xgboost("xgboost", json!({"type": "model/xgboost+json", "definition": tree()}))]
#[case::xgboost_as_a_chance("xgboost_as_a_chance", json!({
    "type": "model/xgboost+json", "definition": {"objective": "reg:logistic", "splits": tree(), "missing_as_zero": true}
}))]
#[case::xgboost_as_it_is_saved("xgboost_as_it_is_saved", json!({"type": "model/xgboost+json+raw", "definition": {"learner": {
    "feature_names": ["body"], "feature_types": ["float"], "objective": {"name": "rank:pairwise"},
    "gradient_booster": {"model": {"trees": [{
        "left_children": [1, -1, -1], "right_children": [2, -1, -1], "split_indices": [0, 0, 0],
        "split_conditions": [0.3, 0.0, 0.0], "base_weights": [0.0, 3.0, 4.0], "default_left": [1, 0, 0]
    }]}}
}}}))]
#[case::ranklib_trees("ranklib_trees", json!({"type": "model/ranklib", "definition": LAMBDA_MART}))]
#[case::ranklib_weights("ranklib_weights", json!({"type": "model/ranklib", "definition": "## Coordinate Ascent\n## x\n1:0.75 2:0.5 3:0.1"}))]
#[case::ranklib_over_a_threshold("ranklib_over_a_threshold", json!({"type": "model/ranklib", "definition": "## RankBoost\n1:0.2:1.5 2:0.3:0.7"}))]
#[case::ranklib_regression("ranklib_regression", json!({"type": "model/ranklib", "definition": "## Linear Regression\n0:0.5 1:1.25"}))]
#[case::ranklib_network("ranklib_network", json!({
    "type": "model/ranklib", "definition": "## RankNet\n1 2\n1\n1\n0 0 0.5\n0 1 1\n0 2 0.25 -1\n1 0 2"
}))]
#[tokio::test]
async fn a_model_ranks_by_the_features(#[case] name: &str, #[case] model: Value) {
    let films = Films::new().await;
    let (status, made) = films.model("m", &model).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");

    let all = films
        .search(&json!({"query": films.sltr(&json!({"model": "m"}))}))
        .await;
    let again = json!({
        "query": {"match": {"title": "rambo"}},
        "rescore": {"window_size": 10, "query": {
            "rescore_query": films.sltr(&json!({"model": "m", "boost": 2})), "query_weight": 0
        }}
    });
    let again = films.search(&again).await;

    films.delete().await;
    let shown = json!({"all": ranked(&all), "again": ranked(&again)});
    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("model", shown);
    });
}

#[tokio::test]
async fn a_set_ranks_by_the_sum_of_the_features_that_are_active() {
    let films = Films::new().await;
    let all = json!({"query": films.sltr(&json!({"featureset": "words"}))});
    let all = films.search(&all).await;
    let one = films.sltr(&json!({"featureset": "words", "active_features": ["title"]}));
    let one = films.search(&json!({"query": one})).await;
    films.delete().await;
    assert_eq!(all["hits"]["total"]["value"], 4);
    assert_json_snapshot!("set", json!({"all": ranked(&all), "title": ranked(&one)}));
}

#[tokio::test]
async fn the_scores_of_the_features_are_logged() {
    let films = Films::new().await;
    let set = |more: Value| {
        let mut query = films.sltr(&json!({"featureset": "words"}));
        if let Value::Object(more) = more {
            query["sltr"].as_object_mut().expect("a query").extend(more);
        }
        query
    };
    let named = json!({
        "query": {"bool": {"filter": [{"terms": {"_id": ["2", "4"]}}, set(json!({"_name": "of"}))]}},
        "ext": {"ltr_log": {"log_specs": [
            {"name": "first", "named_query": "of"}, {"named_query": "of", "missing_as_zero": true}
        ]}}
    });
    let mut piped = named.clone();
    piped["search_pipeline"] =
        json!({"request_processors": [{"filter_query": {"query": {"match_all": {}}}}]});
    let named = films.search(&named).await;
    let piped = films.search(&piped).await;
    let rescored = json!({
        "query": {"match": {"body": "rambo"}},
        "rescore": {"window_size": 10, "query": {"rescore_query": set(json!({}))}},
        "ext": {"ltr_log": {"log_specs": {"rescore_index": 0}}}
    });
    let rescored = films.search(&rescored).await;
    films.delete().await;
    let logs = |answer: &Value| -> Value {
        let hits = answer["hits"]["hits"].as_array().expect("hits");
        hits.iter()
            .map(|hit| json!([hit["_id"], hit["fields"]["_ltrlog"], hit["matched_queries"]]))
            .collect()
    };
    assert_eq!(logs(&piped), logs(&named));
    let shown = json!({"named": logs(&named), "rescored": logs(&rescored)});
    assert_eq!(shown["named"][0][2], json!(["of"]));
    insta::with_settings!({sort_maps => true}, {
        assert_json_snapshot!("logs", shown, {
            ".**.value" => insta::rounded_redaction(4)
        });
    });
}

#[rstest]
#[case::words("unique_terms_count")]
#[case::rare("max_classic_idf")]
#[case::documents("sum_raw_df")]
#[case::occurrences("mean_raw_ttf")]
#[case::spread("stddev_raw_ttf")]
#[case::count("sum_raw_tf")]
#[case::least_count("min_raw_tf")]
#[case::places("avg_raw_tp")]
#[tokio::test]
async fn a_match_is_explored(#[case] kind: &str) {
    let films = Films::new().await;
    let query = json!({"match": {"body": "rambo fights"}});
    let query = json!({"match_explorer": {"type": kind, "query": query}});
    let answer = films.search(&json!({"query": query})).await;
    films.delete().await;
    insta::with_settings!({snapshot_suffix => kind}, {
        assert_json_snapshot!("explorer", ranked(&answer));
    });
}

#[rstest]
#[case::documents("df", "max")]
#[case::rare("idf", "sum")]
#[case::count("tf", "stddev")]
#[case::occurrences("ttf", "min")]
#[case::places("tp", "max")]
#[case::matches("matches", "max")]
#[case::unique("unique", "max")]
#[case::more_than_one("df * idf + tf", "sum")]
#[tokio::test]
async fn words_have_statistics(#[case] expression: &str, #[case] aggregate: &str) {
    let films = Films::new().await;
    let query = json!({"term_stat": {
        "expr": expression, "aggr": aggregate, "terms": ["rambo", "Fights"], "fields": ["title", "body"]
    }});
    let answer = films.search(&json!({"query": query})).await;
    films.delete().await;
    let name = expression.replace([' ', '*', '+'], "");
    insta::with_settings!({snapshot_suffix => format!("{name}_{aggregate}")}, {
        assert_json_snapshot!("words", ranked(&answer));
    });
}

#[tokio::test]
async fn a_model_may_be_in_the_request() {
    let films = Films::new().await;
    let query = json!({"ltr": {
        "model": {"source": LAMBDA_MART, "lang": "ranklib"}, "features": [{"match": {"title": "rambo"}}]
    }});
    let answer = films.search(&json!({"query": query})).await;
    films.delete().await;
    assert_json_snapshot!("inline", ranked(&answer));
}

#[rstest]
#[case::no_params(json!({"params": {}}), "Missing required param(s): [keywords]")]
#[case::another_feature(
    json!({"active_features": ["title", "zz"]}), "Feature: [zz] provided in active_features does not exist"
)]
#[tokio::test]
async fn a_query_that_misses_something_fails_on_the_shard(
    #[case] more: Value,
    #[case] reason: &str,
) {
    let films = Films::new().await;
    let mut query = films.sltr(&json!({"featureset": "words"}));
    for (name, value) in more.as_object().expect("parameters") {
        query["sltr"][name] = value.clone();
    }
    let refused = films.refused(&query).await;
    films.delete().await;
    let kind = json!("illegal_argument_exception");
    assert_eq!(refused, (400, kind, json!(reason)));
}

#[rstest]
#[case::no_model(json!({"sltr": {"params": {}}}), "Either [model] or [featureset] must be set.")]
#[case::no_params(json!({"sltr": {"model": "m"}}), "Field [params] is mandatory.")]
#[case::no_type(json!({"match_explorer": {"query": {"match_all": {}}}}), "Field [type] is mandatory")]
#[tokio::test]
async fn a_query_that_is_not_complete_is_refused(#[case] query: Value, #[case] reason: &str) {
    let films = Films::new().await;
    let refused = films.refused(&query).await;
    films.delete().await;
    let said = refused.2.as_str().expect("a reason").trim_end_matches('.');
    assert_eq!((refused.0, said), (400, reason.trim_end_matches('.')));
}

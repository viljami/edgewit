//! `match_explorer` and `term_stat`: numbers about the words of a query. Of the four titles two have `rambo`, one of them
//! twice, and two have `rocky`.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Films, films};

#[rstest]
#[case::words("unique_terms_count", "0:2.0 1:2.0 2:2.0 3:2.0")]
#[case::documents("sum_raw_df", "0:4.0 1:4.0 2:4.0 3:4.0")]
#[case::fewest_documents("min_raw_df", "0:2.0 1:2.0 2:2.0 3:2.0")]
#[case::occurrences("sum_raw_ttf", "0:5.0 1:5.0 2:5.0 3:5.0")]
#[case::most_occurrences("max_raw_ttf", "0:3.0 1:3.0 2:3.0 3:3.0")]
#[case::spread("stddev_raw_ttf", "0:0.5 1:0.5 2:0.5 3:0.5")]
#[case::count("sum_raw_tf", "1:3.0 0:1.0 2:1.0")]
#[case::mean_count("mean_raw_tf", "1:1.5 0:1.0 2:1.0")]
#[case::first_place("min_raw_tp", "0:1.0 1:1.0 2:1.0")]
#[case::last_place("max_raw_tp", "1:3.0 0:1.0 2:1.0")]
#[case::unknown("zork", "! Unknown ExplorerQuery type [zork]")]
#[case::unknown_together("zork_raw_tf", "! Unknown ExplorerQuery type [zork_raw_tf]")]
#[case::no_mean_of_places("mean_raw_tp", "! Unknown ExplorerQuery type [mean_raw_tp]")]
fn a_match_is_explored(films: Films, #[case] kind: &str, #[case] expected: &str) {
    let query = json!({"match": {"title": "rambo rocky"}});
    let query = json!({"match_explorer": {"type": kind, "query": query}});
    assert_eq!(films.scores(&query), expected);
}

#[rstest]
#[case::documents(json!({"expr": "df", "aggr": "max"}), "0:2.0 1:2.0 2:2.0 3:2.0")]
#[case::occurrences(json!({"expr": "ttf", "aggr": "SUM"}), "0:5.0 1:5.0 2:5.0 3:5.0")]
#[case::count(json!({"expr": "tf"}), "1:1.5 0:0.5 2:0.5 3:0.0")]
#[case::matches(json!({"expr": "matches", "aggr": "max"}), "1:2.0 0:1.0 2:1.0 3:0.0")]
#[case::unique(json!({"expr": "unique * 2 + 1", "aggr": "min"}), "0:5.0 1:5.0 2:5.0 3:5.0")]
#[case::not_boosted(json!({"expr": "unique", "aggr": "max", "boost": 5}), "0:2.0 1:2.0 2:2.0 3:2.0")]
#[case::analyzed(json!({"expr": "tf", "aggr": "sum", "analyzer": "whitespace"}), "1:2.0 0:1.0 2:0.0 3:0.0")]
#[case::exact(json!({"expr": "tf", "aggr": "sum", "fields": ["tag"], "terms": ["rocky"]}), "2:1.0 0:0.0 1:0.0 3:0.0")]
fn words_have_statistics(films: Films, #[case] more: Value, #[case] expected: &str) {
    assert_eq!(films.scores(&stat(&more)), expected);
}

#[rstest]
#[case::name(json!({"expr": "zork"}), "[term_stat] does not know [zork] in the expression")]
#[case::expression(json!({"expr": "df +"}), "compile error")]
#[case::aggregate(json!({"expr": "df", "aggr": "zork"}), "No enum constant AggrType.ZORK")]
#[case::of_positions(json!({"expr": "df", "pos_aggr": "zork"}), "No enum constant AggrType.ZORK")]
#[case::analyzer(json!({"expr": "df", "analyzer": "zork"}), "No analyzer found for [zork]")]
#[case::field(json!({"expr": "df", "fields": ["zork"]}), "No analyzer found for [null]")]
fn statistics_that_are_not_there_fail_on_the_shard(
    films: Films,
    #[case] more: Value,
    #[case] why: &str,
) {
    let scores = films.scores(&stat(&more));
    assert!(scores.starts_with("! ") && scores.contains(why), "{scores}");
}

fn stat(more: &Value) -> Value {
    let mut query = json!({"terms": ["Rambo", "ROCKY", "rambo"], "fields": ["title"]});
    let more = more.as_object().unwrap().clone();
    query.as_object_mut().unwrap().extend(more);
    json!({"term_stat": query})
}

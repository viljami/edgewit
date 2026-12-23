use rstest::rstest;

use super::*;

fn params(text: &str) -> Vec<(String, String)> {
    let pairs = text.split('&').filter_map(|pair| pair.split_once('='));
    pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

#[test]
fn alerts_are_sorted_by_the_name_of_their_monitor() {
    let expected = json!({
        "query": {"bool": {"filter": []}},
        "sort": [{"monitor_name.keyword": {"order": "asc"}}],
        "from": 0,
        "size": 20,
        "version": true,
        "track_total_hits": true,
    });
    assert_eq!(
        alerts(&params("alertState=ALL&severityLevel=ALL&monitorId=")),
        Ok(expected)
    );
}

#[test]
fn alerts_are_picked_by_the_parameters() {
    let found = alerts(&params(
        "monitorId=m1&alertState=ACTIVE&severityLevel=2&searchString=disk full&size=5&startIndex=10\
         &sortString=start_time&sortOrder=desc&missing=_last",
    ))
    .unwrap();
    assert_eq!(
        found["query"]["bool"]["filter"],
        json!([
            {"term": {"monitor_id": "m1"}},
            {"term": {"state": "ACTIVE"}},
            {"term": {"severity": "2"}},
            {"query_string": {
                "query": "disk full",
                "default_operator": "and",
                "fields": ["monitor_name", "trigger_name"],
            }},
        ])
    );
    assert_eq!(
        found["sort"],
        json!([{"start_time": {"order": "desc", "missing": "_last"}}])
    );
    assert_eq!((&found["from"], &found["size"]), (&json!(10), &json!(5)));
}

#[test]
fn a_size_that_is_no_number_is_refused() {
    let reason = "Failed to parse int parameter [size] with value [x]";
    assert_eq!(alerts(&params("size=x")), Err(Refusal::bad(reason)));
}

fn entries() -> Vec<Entry> {
    [
        ("a", json!({"name": "Disk full", "monitor_type": "query_level_monitor", "enabled": true, "n": 10, "by": "Ann Lee",
            "triggers": [{"severity": "1"}, {"severity": "2"}]})),
        ("b", json!({"name": "CPU high", "monitor_type": "bucket_level_monitor", "enabled": false, "n": 9})),
        ("c", json!({"name": "disk errors", "monitor_type": "query_level_monitor", "enabled": true})),
    ]
    .into_iter()
    .map(|(id, source)| Entry { id: id.to_owned(), source })
    .collect()
}

fn found(body: &Value) -> Result<(usize, String), Refusal> {
    let entries = entries();
    let (total, page) = monitors(body, &entries)?;
    Ok((
        total,
        page.into_iter().map(|at| entries[at].id.as_str()).collect(),
    ))
}

#[rstest]
#[case::empty(json!({}), "abc")]
#[case::all(json!({"match_all": {}}), "abc")]
#[case::none(json!({"match_none": {}}), "")]
#[case::ids(json!({"ids": {"values": ["b", "z"]}}), "b")]
#[case::id_term(json!({"terms": {"_id": ["a", "c"]}}), "ac")]
#[case::exact(json!({"term": {"monitor.name.keyword": "Disk full"}}), "a")]
#[case::exact_by_letter(json!({"term": {"monitor.name.keyword": "disk full"}}), "")]
#[case::word(json!({"term": {"monitor.name": {"value": "disk"}}}), "ac")]
#[case::other_field(json!({"term": {"monitor.monitor_type": "bucket_level_monitor"}}), "b")]
#[case::flag(json!({"term": {"monitor.enabled": true, "boost": 1.0}}), "ac")]
#[case::through_lists(json!({"term": {"triggers.severity": "2"}}), "a")]
#[case::match_any(json!({"match": {"name": {"query": "FULL high"}}}), "ab")]
#[case::match_exact(json!({"match": {"monitor_type": "bucket_level_monitor"}}), "b")]
#[case::phrase(json!({"match_phrase": {"name": "disk full"}}), "a")]
#[case::phrase_in_order(json!({"match_phrase": {"name": "full disk"}}), "")]
#[case::whole_words(json!({"match_phrase": {"name": "disk fu"}}), "")]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"name": "disk fu"}}), "a")]
#[case::prefix(json!({"prefix": {"name": "err"}}), "c")]
#[case::exact_prefix(json!({"prefix": {"name.keyword": "Disk"}}), "a")]
#[case::wildcard(json!({"wildcard": {"name": {"value": "*rr*s"}}}), "c")]
#[case::exact_wildcard(json!({"wildcard": {"monitor_type": {"wildcard": "bucket*"}}}), "b")]
#[case::exists(json!({"exists": {"field": "n"}}), "ab")]
#[case::query_string(json!({"query_string": {"query": "dis* AND err*"}}), "c")]
#[case::query_string_words(json!({"query_string": {"query": "Disk Full"}}), "a")]
#[case::phrase_of_an_exact_field(json!({"match_phrase": {"by": "Ann Lee"}}), "a")]
#[case::part_of_an_exact_field(json!({"match_phrase": {"by": "Lee"}}), "")]
#[case::word_of_an_exact_field(json!({"match": {"by": "Lee"}}), "")]
#[case::start_of_a_word(json!({"prefix": {"name": "fu"}}), "a")]
#[case::start_of_a_word_in_an_exact_field(json!({"prefix": {"by": "lee"}}), "")]
#[case::wildcard_in_an_exact_field(json!({"wildcard": {"by": "lee*"}}), "")]
#[case::wildcard_once_only(json!({"wildcard": {"name": "*disk*disk*"}}), "")]
#[case::nested(json!({"nested": {"path": "x", "query": {"match": {"name": "cpu"}}}}), "b")]
#[case::must(json!({"bool": {"must": [{"match": {"name": "disk"}}, {"exists": {"field": "n"}}]}}), "a")]
#[case::filter(json!({"bool": {"filter": {"match": {"name": "disk"}}}}), "ac")]
#[case::must_not(json!({"bool": {"must_not": [{"match": {"name": "disk"}}]}}), "b")]
#[case::should(json!({"bool": {"should": [{"match": {"name": "full"}}, {"match": {"name": "cpu"}}]}}), "ab")]
#[case::should_beside_must(
    json!({"bool": {"must": [{"match_all": {}}], "should": [{"match": {"name": "full"}}]}}),
    "abc"
)]
#[case::should_two(
    json!({"bool": {"should": [{"match": {"name": "disk"}}, {"match": {"name": "full"}}],
        "minimum_should_match": "2"}}),
    "a"
)]
fn a_query_finds_monitors(#[case] query: Value, #[case] ids: &str) {
    assert_eq!(
        found(&json!({"query": query})),
        Ok((ids.len(), ids.to_owned()))
    );
}

#[rstest]
#[case::by_name(json!({"sort": {"monitor.name.keyword": "asc"}}), "bac")]
#[case::downwards(json!({"sort": [{"name.keyword": {"order": "desc"}}]}), "cab")]
#[case::numbers_by_size(json!({"sort": ["n"]}), "bac")]
#[case::then_by_the_next(json!({"sort": ["monitor_type", {"name.keyword": "desc"}]}), "bca")]
#[case::page(json!({"from": 1, "size": 1}), "b")]
#[case::count_alone(json!({"size": 0}), "")]
fn monitors_come_sorted_and_in_pages(#[case] body: Value, #[case] ids: &str) {
    assert_eq!(found(&body), Ok((3, ids.to_owned())));
}

#[rstest]
#[case::aggregation(json!({"aggs": {}}), "[aggs] is not supported by Edgewit in a search over monitors")]
#[case::query(
    json!({"query": {"range": {}}}),
    "[range] is not supported by Edgewit in a search over monitors"
)]
#[case::sort(json!({"sort": [1]}), "[sort] is not supported by Edgewit in a search over monitors")]
#[case::size(json!({"size": -1}), "[size] must be a whole number")]
fn a_search_that_cannot_be_done_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(found(&body), Err(Refusal::bad(reason)));
}

#[test]
fn an_answer_has_the_score_of_its_hits() {
    let found = answer(3, &[json!({"_id": "a"})]);
    assert_eq!(
        found["hits"]["total"],
        json!({"value": 3, "relation": "eq"})
    );
    assert_eq!(
        (
            &found["hits"]["max_score"],
            &found["hits"]["hits"][0]["_id"]
        ),
        (&json!(1.0), &json!("a"))
    );
    assert_eq!(answer(0, &[])["hits"]["max_score"], Value::Null);
}

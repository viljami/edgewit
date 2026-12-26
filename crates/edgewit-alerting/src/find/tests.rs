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

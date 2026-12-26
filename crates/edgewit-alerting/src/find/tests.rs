use super::*;

fn params(text: &str) -> Vec<(String, String)> {
    let pairs = text.split('&').filter_map(|pair| pair.split_once('='));
    pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// Leaves out the alerts of workflows and those that are only noted for one.
fn of_monitors() -> Value {
    json!({"bool": {"must_not": [{"term": {"monitor_id": ""}}, {"term": {"state": "AUDIT"}}]}})
}

#[test]
fn alerts_of_workflows_are_picked_by_the_parameters() {
    let found = of_workflows(&params(
        "workflowIds=w1,w2&alertIds=a&alertState=ACTIVE&severityLevel=ALL&searchString=x",
    ))
    .unwrap();
    assert_eq!(
        found["query"]["bool"]["filter"],
        json!([
            {"term": {"monitor_id": ""}},
            {"terms": {"workflow_id": ["w1", "w2"]}},
            {"terms": {"id": ["a"]}},
            {"terms": {"state": ["ACTIVE"]}},
            {"query_string": {
                "query": "x",
                "default_operator": "and",
                "fields": ["workflow_name", "trigger_name"],
            }},
        ])
    );
}

#[test]
fn alerts_are_sorted_by_the_name_of_their_monitor() {
    let expected = json!({
        "query": {"bool": {"filter": [of_monitors()]}},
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
            of_monitors(),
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

#[test]
fn findings_are_sorted_by_their_ids() {
    let found = findings(&[]).unwrap();
    assert_eq!(found["query"], json!({"bool": {"filter": []}}));
    assert_eq!(found["sort"], json!([{"id": {"order": "asc"}}]));
}

#[test]
fn findings_are_picked_by_id_and_words() {
    let params = [("findingId", "f1"), ("searchString", "west")];
    let params = params.map(|(name, value)| (name.to_owned(), value.to_owned()));
    let filter = findings(&params).unwrap()["query"]["bool"]["filter"].clone();
    assert_eq!(filter[0], json!({"term": {"id": "f1"}}));
    assert_eq!(filter[1]["query_string"]["query"], "west");
}

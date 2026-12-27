//! Searches that so many documents match that every id of the shard gets a number first (ADR 0275).

use std::collections::BTreeMap;

use super::*;

const QUESTIONS: usize = 1100;
const ANSWERS: usize = 4000;

/// The `n` of a question or an answer.
fn number(at: usize) -> usize {
    at * 7 % 5
}

/// The question of an answer; some do not exist.
fn question(answer: usize) -> usize {
    (answer * 7 + answer / 1000) % (QUESTIONS + 50)
}

/// Questions and answers over `segments` segments.
fn posts(segments: usize) -> Items {
    let items = empty();
    let each = ANSWERS / segments;
    for answer in 0..ANSWERS {
        let source =
            json!({"j": child("a", &format!("q{}", question(answer))), "n": number(answer)});
        items.put(&format!("a{answer}"), &source);
        if answer % 3 == 0 && answer / 3 < QUESTIONS {
            let at = answer / 3;
            items.put(&format!("q{at}"), &json!({"j": "q", "n": number(at)}));
        }
        if answer % each == each - 1 {
            items.engine.refresh("items").unwrap();
        }
    }
    items
}

/// The ids that `query` finds, each with its score.
fn scores(items: &Items, query: &Value) -> BTreeMap<String, f64> {
    let hits = items
        .search(&json!({"query": query, "size": 10_000}))
        .unwrap()
        .hits;
    hits.iter()
        .map(|hit| {
            (
                hit["_id"].as_str().unwrap().to_owned(),
                hit["_score"].as_f64().unwrap(),
            )
        })
        .collect()
}

/// `n` as the score of the documents where it is at least 1.
fn by_number() -> Value {
    let query = json!({"range": {"n": {"gte": 1}}});
    json!({"function_score": {"query": query, "field_value_factor": {"field": "n"}, "boost_mode": "replace"}})
}

#[rstest]
#[case::one_segment(1)]
#[case::several_segments(4)]
fn parents_have_what_their_children_make(#[case] segments: usize) {
    let mut made: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for answer in (0..ANSWERS).filter(|answer| number(*answer) > 0) {
        if question(answer) < QUESTIONS {
            made.entry(format!("q{}", question(answer)))
                .or_default()
                .push(number(answer));
        }
    }
    let items = posts(segments);

    for mode in ["sum", "max", "none"] {
        let query = json!({"has_child": {"type": "a", "query": by_number(), "score_mode": mode, "min_children": 3}});
        let expected =
            made.iter()
                .filter(|(_, numbers)| numbers.len() >= 3)
                .map(|(id, numbers)| {
                    let score = match mode {
                        "sum" => numbers.iter().sum(),
                        "max" => *numbers.iter().max().unwrap(),
                        _ => 1,
                    };
                    (id.clone(), f64::from(u32::try_from(score).unwrap()))
                });
        assert_eq!(scores(&items, &query), expected.collect(), "{mode}");
    }
}

/// What was written since the last search is found too.
#[rstest]
#[case::one_segment(1)]
#[case::several_segments(4)]
fn children_have_the_score_of_their_parent(#[case] segments: usize) {
    let items = posts(segments);
    let query = json!({"has_parent": {"parent_type": "q", "score": true, "query": {
        "function_score": {"field_value_factor": {"field": "n"}, "boost_mode": "replace"},
    }}});
    let mut expected: BTreeMap<String, f64> = (0..ANSWERS)
        .filter(|answer| question(*answer) < QUESTIONS)
        .map(|answer| {
            let score = u32::try_from(number(question(answer))).unwrap();
            (format!("a{answer}"), f64::from(score))
        })
        .collect();
    assert_eq!(scores(&items, &query), expected);

    items.put("a", &json!({"j": child("a", "new"), "n": 1}));
    items.put("new", &json!({"j": "q", "n": 9}));
    items.engine.refresh("items").unwrap();

    expected.insert("a".to_owned(), 9.0);
    assert_eq!(scores(&items, &query), expected);
}

#[rstest]
#[case::one_segment(1)]
#[case::several_segments(4)]
fn buckets_lead_to_many_relatives(#[case] segments: usize) {
    let items = posts(segments);
    let sum = json!({"n": {"sum": {"field": "n"}}});
    let body = json!({"size": 0, "aggs": {"by": {
        "terms": {"field": "n", "order": {"_key": "asc"}},
        "aggs": {"down": {"children": {"type": "a"}, "aggs": sum}, "up": {"parent": {"type": "a"}, "aggs": sum}},
    }}});
    let expected = (0..5).map(|n| {
        let down: Vec<usize> = (0..ANSWERS)
            .filter(|answer| question(*answer) < QUESTIONS && number(question(*answer)) == n)
            .map(number)
            .collect();
        let mut up: Vec<usize> = (0..ANSWERS)
            .filter(|answer| number(*answer) == n)
            .map(question)
            .filter(|question| *question < QUESTIONS)
            .collect();
        up.sort_unstable();
        up.dedup();
        let up: Vec<usize> = up.into_iter().map(number).collect();
        [down, up].map(|led| (led.len(), led.iter().sum::<usize>()))
    });

    let shown = aggregated(&items, &body);

    let buckets = shown["by"]["buckets"].as_array().unwrap().iter();
    let shown = buckets.map(|bucket| {
        ["down", "up"].map(|side| {
            let sum = bucket[side]["n"]["value"].as_f64().unwrap();
            (bucket[side]["doc_count"].clone(), sum)
        })
    });
    let expected = expected.map(|sides| {
        sides.map(|(count, sum)| (json!(count), f64::from(u32::try_from(sum).unwrap())))
    });
    assert_eq!(shown.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
}

/// The relatives of several buckets lie among each other, and a query only goes forward.
#[rstest]
#[case::one_segment(1)]
#[case::several_segments(4)]
fn queries_see_the_relatives_of_every_bucket(#[case] segments: usize) {
    let items = posts(segments);
    let some = json!({"some": {"filter": {"range": {"n": {"gte": 3}}}}});
    let body = json!({"size": 0, "aggs": {"by": {
        "terms": {"field": "n", "order": {"_key": "asc"}},
        "aggs": {"down": {"children": {"type": "a"}, "aggs": some}},
    }}});
    let expected = (0..5).map(|n| {
        let led = (0..ANSWERS)
            .filter(|answer| question(*answer) < QUESTIONS && number(question(*answer)) == n);
        led.filter(|answer| number(*answer) >= 3).count()
    });

    let shown = aggregated(&items, &body);

    let buckets = shown["by"]["buckets"].as_array().unwrap().iter();
    let counts = buckets.map(|bucket| bucket["down"]["some"]["doc_count"].clone());
    let expected = expected.map(|count| json!(count));
    assert_eq!(counts.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
}

/// An id that no match has is not joined, though it has a number too.
#[rstest]
#[case::one_segment(1)]
#[case::several_segments(4)]
fn ids_without_a_match_have_no_relatives(#[case] segments: usize) {
    let items = posts(segments);
    let ids = |query: &Value| -> Vec<String> { scores(&items, query).into_keys().collect() };
    let in_order = |mut ids: Vec<String>| {
        ids.sort_unstable();
        ids
    };

    let left_out = ["q0", "q1", "q2"];
    let query = json!({"has_parent": {"parent_type": "q", "query": {
        "bool": {"must_not": {"ids": {"values": left_out}}},
    }}});
    let answers = (0..ANSWERS).filter(|answer| (3..QUESTIONS).contains(&question(*answer)));
    let expected = answers.map(|answer| format!("a{answer}")).collect();
    assert_eq!(ids(&query), in_order(expected));

    let mut made = vec![0; QUESTIONS];
    for answer in (0..ANSWERS).filter(|answer| number(*answer) < 2) {
        if let Some(count) = made.get_mut(question(answer)) {
            *count += 1;
        }
    }
    let query = json!({"has_child": {
        "type": "a", "query": {"range": {"n": {"lt": 2}}}, "min_children": 0, "max_children": 1,
    }});
    let once = (0..QUESTIONS).filter(|at| made[*at] == 1);
    let expected = once.map(|at| format!("q{at}")).collect();
    assert_eq!(ids(&query), in_order(expected));
}

/// Many answers to few questions: these are looked up by their ids.
#[rstest]
#[case::one_segment(1)]
#[case::several_segments(4)]
fn many_children_lead_to_few_parents(#[case] segments: usize) {
    let items = empty();
    for at in 0..2400 {
        // The first half are answers to `q1`, `q3` and `q5`, of which `q5` is not written.
        let question = if at < 1200 { at % 3 * 2 + 1 } else { at };
        let source = json!({"j": child("a", &format!("q{question}")), "n": at / 1200});
        items.put(&format!("a{at}"), &source);
        if at < 5 {
            items.put(&format!("q{at}"), &json!({"j": "q", "n": at}));
        }
        if at % (2400 / segments) == 0 {
            items.engine.refresh("items").unwrap();
        }
    }
    items.engine.refresh("items").unwrap();
    // The numbers of all ids are there from the second search on.
    for _ in 0..2 {
        let query = json!({"has_child": {
            "type": "a", "query": {"term": {"n": 0}}, "score_mode": "sum",
        }});
        let expected = ["q1", "q3"].map(|id| (id.to_owned(), 400.0));
        assert_eq!(scores(&items, &query), expected.into());

        let every = json!({"has_child": {"type": "a", "query": {"match_all": {}}}});
        let expected = ["q1", "q3"].map(|id| (id.to_owned(), 1.0));
        assert_eq!(scores(&items, &every), expected.into());
    }
}

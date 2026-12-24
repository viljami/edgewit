use serde_json::{Value, json};

use super::{Group, PAGE, aggregates, body, page, passes, rows};
use crate::{
    mapping::Mappings,
    sql::{
        SqlError,
        expression::{Context, Dialect},
        parser::select_of,
        rows::columns,
    },
};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "d": {"type": "double"}, "ts": {"type": "date"},
        "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
    }}))
    .unwrap_or_default()
}

fn group(key: Value, count: u64, values: Vec<Value>) -> Group {
    Group {
        keys: vec![key],
        count,
        values,
    }
}

fn grouped(sql: &str, groups: &[Group]) -> Vec<Vec<Value>> {
    let select = select_of(sql);
    let found = aggregates(&select);
    let columns = columns(&select, &mappings()).unwrap_or_default();
    rows(&select, &columns, &found, &mappings(), groups)
}

#[test]
fn aggregates_of_having_and_order_are_computed_once() {
    let select = select_of(
        "SELECT k, count(*), sum(n) AS s FROM a GROUP BY k HAVING sum(n) > 1 ORDER BY avg(d), count(*)",
    );

    let names: Vec<String> = aggregates(&select)
        .into_iter()
        .map(|aggregate| aggregate.name)
        .collect();

    assert_eq!(names, ["count(*)", "sum(n)", "avg(d)"]);
}

#[test]
fn a_group_by_becomes_a_composite_of_terms_with_its_metrics() {
    let select =
        select_of("SELECT t, count(*), count(DISTINCT k), max(n) FROM a WHERE n > 1 GROUP BY t");
    let found = aggregates(&select);

    let searched = body(
        &select,
        &found,
        (&mappings(), &Context::new(Dialect::Sql)),
        &[false],
        Some(&json!({"g0": "x"})),
    );

    assert_eq!(
        searched,
        Ok(
            json!({"size": 0, "query": {"range": {"n": {"gt": 1}}}, "aggs": {"groups": {
                "composite": {
                    "size": PAGE,
                    "sources": [{"g0": {"terms": {"field": "t.raw"}}}],
                    "after": {"g0": "x"},
                },
                "aggs": {"a1": {"cardinality": {"field": "k"}}, "a2": {"max": {"field": "n"}}},
            }}})
        )
    );
}

#[test]
fn aggregates_without_group_by_count_every_hit() {
    let select = select_of("SELECT count(*), avg(n) FROM a");
    let found = aggregates(&select);

    let searched = body(
        &select,
        &found,
        (&mappings(), &Context::new(Dialect::Sql)),
        &[],
        None,
    );
    let (groups, after) = page(
        &select,
        &found,
        &[],
        &json!({"hits": {"total": {"value": 4}}, "aggregations": {"a1": {"value": 2.5}}}),
    );

    assert_eq!(
        searched,
        Ok(
            json!({"size": 0, "track_total_hits": true, "query": {"match_all": {}},
            "aggs": {"a1": {"avg": {"field": "n"}}}})
        )
    );
    assert_eq!(
        (groups, after),
        (
            vec![Group {
                keys: vec![],
                count: 4,
                values: vec![Value::Null, json!(2.5)]
            }],
            None
        )
    );
}

#[test]
fn an_unknown_field_is_refused() {
    let select = select_of("SELECT sum(nope) FROM a");

    assert_eq!(
        body(
            &select,
            &aggregates(&select),
            (&mappings(), &Context::new(Dialect::Sql)),
            &[],
            None
        ),
        Err(SqlError::unknown_field("nope"))
    );
}

#[test]
fn a_full_page_asks_for_the_next() {
    let select = select_of("SELECT k FROM a GROUP BY k");
    let buckets: Vec<Value> = (0..PAGE)
        .map(|number| json!({"key": {"g0": number.to_string()}, "doc_count": 1}))
        .collect();

    let (groups, after) = page(
        &select,
        &[],
        &[false],
        &json!({"aggregations": {"groups": {"buckets": buckets, "after_key": {"g0": "999"}}}}),
    );

    assert_eq!(groups.len(), 1000);
    assert_eq!(after, Some(json!({"g0": "999"})));
}

#[test]
fn rows_show_keys_aggregates_and_null_for_fields_not_grouped() {
    let found = grouped(
        "SELECT k, n, count(*), sum(n), avg(n), max(ts) FROM a GROUP BY k",
        &[
            group(
                Value::Null,
                1,
                vec![Value::Null, json!(0.0), Value::Null, Value::Null],
            ),
            group(
                json!("a"),
                2,
                vec![
                    Value::Null,
                    json!(7.0),
                    json!(3.5),
                    json!(1_706_832_000_000.0),
                ],
            ),
        ],
    );

    assert_eq!(
        found,
        vec![
            vec![
                Value::Null,
                Value::Null,
                json!(1),
                json!(0),
                Value::Null,
                Value::Null
            ],
            vec![
                json!("a"),
                Value::Null,
                json!(2),
                json!(7),
                json!(3.5),
                json!("2024-02-02 00:00:00")
            ],
        ]
    );
}

#[test]
fn having_order_offset_and_limit_apply_to_the_groups() {
    let found = grouped(
        "SELECT k, count(*) AS c FROM a GROUP BY k HAVING c > 1 AND k LIKE '_%' ORDER BY c DESC, k LIMIT 2 OFFSET 1",
        &[
            group(json!("a"), 3, vec![Value::Null]),
            group(json!("b"), 5, vec![Value::Null]),
            group(json!("c"), 3, vec![Value::Null]),
            group(json!("d"), 1, vec![Value::Null]),
            group(Value::Null, 9, vec![Value::Null]),
        ],
    );

    assert_eq!(
        found,
        vec![vec![json!("a"), json!(3)], vec![json!("c"), json!(3)]]
    );
}

#[test]
fn each_pass_searches_the_groups_missing_some_fields() {
    let select = select_of("SELECT k, n, count(*) FROM a GROUP BY k, n");

    let searched = body(
        &select,
        &aggregates(&select),
        (&mappings(), &Context::new(Dialect::Sql)),
        &[false, true],
        None,
    );

    assert_eq!(
        passes(&select),
        [[false, false], [true, false], [false, true], [true, true]]
    );
    assert_eq!(
        searched,
        Ok(
            json!({"size": 0, "query": {"bool": {"filter": [{"match_all": {}}], "must_not": [{"exists": {"field": "n"}}]}},
            "aggs": {"groups": {"composite": {"size": PAGE, "sources": [{"g0": {"terms": {"field": "k"}}}]}, "aggs": {}}}})
        )
    );
}

#[test]
fn a_pass_of_only_missing_fields_shows_a_group_only_when_it_has_rows() {
    let select = select_of("SELECT k, count(*) FROM a GROUP BY k");
    let answer = |count: u64| json!({"hits": {"total": {"value": count}}, "aggregations": {}});

    let (empty, _) = page(&select, &[], &[true], &answer(0));
    let (found, _) = page(&select, &[], &[true], &answer(2));

    assert_eq!(empty, vec![]);
    assert_eq!(found, vec![group(Value::Null, 2, vec![])]);
}

#[test]
fn boolean_keys_show_as_booleans() {
    let select = select_of("SELECT b FROM a GROUP BY b");
    let mappings =
        Mappings::parse(&json!({"properties": {"b": {"type": "boolean"}}})).unwrap_or_default();
    let columns = columns(&select, &mappings).unwrap_or_default();

    let found = rows(
        &select,
        &columns,
        &[],
        &mappings,
        &[group(json!(1), 1, vec![]), group(json!(0), 1, vec![])],
    );

    assert_eq!(found, vec![vec![json!(false)], vec![json!(true)]]);
}

//! Pages of `composite` and `multi_terms` over two indices, against the buckets counted from the documents themselves.

use std::{cmp::Ordering, collections::BTreeMap, sync::Arc};

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::Change,
};

const MEMORY: usize = 15 << 20;

/// The indices `a` and `b`, which share values of the keyword `k`, the long `n`, the boolean `on` and the date `day`.
struct Indices {
    _dir: TempDir,
    engine: Engine,
    docs: Vec<Value>,
}

impl Indices {
    fn aggregate(&self, aggregation: &Value) -> Value {
        let body = json!({"size": 0, "aggs": {"found": aggregation}}).to_string();
        let node = json_tree::parse(&body).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        let targets = self.engine.targets("a,b").unwrap();
        let result = search::search(&targets, &request).unwrap();
        result.aggregations.unwrap()["found"].take()
    }

    /// The documents and the sum of `n` for each pair of `fields`' values.
    fn counted(&self, fields: [&str; 2]) -> Vec<Pair> {
        let mut pairs: BTreeMap<String, Pair> = BTreeMap::new();
        for doc in &self.docs {
            let key = fields.map(|field| doc[field].clone());
            let pair = pairs.entry(format!("{key:?}")).or_insert(Pair {
                key,
                count: 0,
                sum: 0,
            });
            pair.count += 1;
            pair.sum += doc["n"].as_i64().unwrap();
        }
        pairs.into_values().collect()
    }
}

struct Pair {
    key: [Value; 2],
    count: u64,
    sum: i64,
}

fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a.as_i64().cmp(&b.as_i64()),
        (Value::String(a), Value::String(b)) => a.cmp(b),
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        _ => panic!("two values of one type: {a} and {b}"),
    }
}

#[fixture]
fn indices() -> Indices {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        MEMORY,
    );
    engine.recover().unwrap();
    let mut docs = Vec::new();
    for (place, name) in ["a", "b"].into_iter().enumerate() {
        let mut meta = IndexMeta::new(name).unwrap();
        meta.mappings = Mappings::parse(&json!({"properties": {
            "k": {"type": "keyword"}, "n": {"type": "long"}, "on": {"type": "boolean"},
            "day": {"type": "date", "format": "yyyy-MM-dd"},
        }}))
        .unwrap();
        engine.catalog().create(meta).unwrap();
        let (_, shard) = engine.index_for(name, "0").unwrap();
        for n in 0..150_usize {
            let day = 1 + n * (n + 1) % 17;
            let doc = json!({
                "k": format!("k{}", (n * n + place) % 13), "n": (n * 7 + place) % 11,
                "on": n % 3 == 0, "day": format!("2026-{:02}-{day:02}", 1 + day % 4),
            });
            let source = doc.to_string();
            shard
                .write(&n.to_string(), |_| Ok(Change::Index(source)))
                .unwrap();
            docs.push(doc);
            if n == 70 {
                // A second segment.
                engine.refresh(name).unwrap();
            }
        }
        engine.refresh(name).unwrap();
    }
    Indices {
        _dir: dir,
        engine,
        docs,
    }
}

#[rstest]
#[case::ascending(["k", "n"], ["asc", "asc"])]
#[case::first_descending(["k", "n"], ["desc", "asc"])]
#[case::second_descending(["n", "k"], ["asc", "desc"])]
#[case::dates(["day", "k"], ["desc", "desc"])]
fn pages_of_a_composite_follow_each_other(
    indices: Indices,
    #[case] fields: [&str; 2],
    #[case] orders: [&str; 2],
) {
    let sources: Vec<Value> = fields
        .iter()
        .zip(orders)
        .map(|(field, order)| {
            if *field == "day" {
                json!({"day": {"date_histogram": {
                    "field": "day", "calendar_interval": "day", "format": "yyyy-MM-dd", "order": order,
                }}})
            } else {
                json!({*field: {"terms": {"field": field, "order": order}}})
            }
        })
        .collect();
    let mut expected = indices.counted(fields);
    expected.sort_by(|a, b| {
        let mut found = Ordering::Equal;
        for (place, order) in orders.iter().enumerate() {
            let one = compare(&a.key[place], &b.key[place]);
            found = found.then(if *order == "desc" { one.reverse() } else { one });
        }
        found
    });
    let expected: Vec<Value> = expected
        .iter()
        .map(|pair| {
            let key = json!({fields[0]: pair.key[0], fields[1]: pair.key[1]});
            json!({"key": key, "doc_count": pair.count, "sum": {"value": f64_of(pair.sum)}})
        })
        .collect();

    let mut shown: Vec<Value> = Vec::new();
    let mut after = None;
    loop {
        let mut composite = json!({"size": 7, "sources": sources});
        if let Some(after) = after {
            composite["after"] = after;
        }
        let page = indices
            .aggregate(&json!({"composite": composite, "aggs": {"sum": {"sum": {"field": "n"}}}}));
        let buckets = page["buckets"].as_array().unwrap();
        if buckets.is_empty() {
            break;
        }
        assert_eq!(page["after_key"], buckets.last().unwrap()["key"]);
        shown.extend(buckets.iter().cloned());
        after = Some(page["after_key"].clone());
    }
    assert_eq!(shown, expected);
}

#[rstest]
#[case::by_count(["k", "n"], json!({"_count": "desc"}), |a: &Pair, b: &Pair| b.count.cmp(&a.count))]
#[case::fewest_first(["on", "k"], json!({"_count": "asc"}), |a: &Pair, b: &Pair| a.count.cmp(&b.count))]
#[case::by_key(["n", "on"], json!({"_key": "asc"}), |_: &Pair, _: &Pair| Ordering::Equal)]
#[case::by_a_metric(["k", "n"], json!({"sum": "desc"}), |a: &Pair, b: &Pair| b.sum.cmp(&a.sum))]
#[case::by_a_stat(["k", "n"], json!({"stats.sum": "desc"}), |a: &Pair, b: &Pair| b.sum.cmp(&a.sum))]
#[case::by_two(["k", "on"], json!([{"_count": "asc"}, {"sum": "desc"}]),
    |a: &Pair, b: &Pair| a.count.cmp(&b.count).then(b.sum.cmp(&a.sum)))]
fn multi_terms_shows_the_first_buckets_and_counts_the_rest(
    indices: Indices,
    #[case] fields: [&str; 2],
    #[case] order: Value,
    #[case] by: impl Fn(&Pair, &Pair) -> Ordering,
    #[values(1, 5, 1000)] size: usize,
    #[values(1, 3)] fewest: u64,
) {
    let mut expected = indices.counted(fields);
    expected.retain(|pair| pair.count >= fewest);
    expected.sort_by(|a, b| {
        by(a, b)
            .then_with(|| compare(&a.key[0], &b.key[0]))
            .then_with(|| compare(&a.key[1], &b.key[1]))
    });
    let other: u64 = expected.iter().skip(size).map(|pair| pair.count).sum();
    let expected: Vec<Value> = expected
        .iter()
        .take(size)
        .map(|pair| {
            // `multi_terms` shows a boolean as text.
            let key = pair.key.clone().map(|value| match value {
                Value::Bool(on) => Value::from(on.to_string()),
                other => other,
            });
            json!([key, pair.count, f64_of(pair.sum)])
        })
        .collect();

    let found = indices.aggregate(&json!({
        "multi_terms": {
            "terms": [{"field": fields[0]}, {"field": fields[1]}],
            "size": size, "min_doc_count": fewest, "order": order,
        },
        "aggs": {"sum": {"sum": {"field": "n"}}, "stats": {"stats": {"field": "n"}}},
    }));

    let shown: Vec<Value> = found["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| json!([bucket["key"], bucket["doc_count"], bucket["sum"]["value"]]))
        .collect();
    assert_eq!(shown, expected);
    assert_eq!(found["sum_other_doc_count"], other);
}

fn f64_of(sum: i64) -> f64 {
    crate::aggs::values::to_f64(sum)
}

/// A number in `after` may be given as text, and is put in its place among the numbers, not among the texts.
#[rstest]
fn after_takes_a_number_as_text(indices: Indices) {
    let page = indices.aggregate(&json!({"composite": {
        "size": 2, "sources": [{"n": {"terms": {"field": "n"}}}], "after": {"n": "2"},
    }}));
    let keys: Vec<&Value> = page["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| &b["key"]["n"])
        .collect();
    assert_eq!(keys, [&json!(3), &json!(4)]);
}

/// The days as `format` shows them, page by page.
fn days(indices: &Indices, format: &str, order: &str) -> Vec<String> {
    let histogram = json!({
        "field": "day", "calendar_interval": "day", "format": format, "order": order,
    });
    let mut composite = json!({"size": 3, "sources": [{"day": {"date_histogram": histogram}}]});
    let mut shown = Vec::new();
    loop {
        let page = indices.aggregate(&json!({ "composite": composite }));
        let buckets = page["buckets"].as_array().unwrap();
        let days = buckets.iter().map(|bucket| bucket["key"]["day"].as_str());
        shown.extend(days.map(|day| day.unwrap().to_owned()));
        if buckets.is_empty() {
            return shown;
        }
        composite["after"] = page["after_key"].clone();
    }
}

#[rstest]
fn dates_page_in_their_order_whatever_the_format(
    indices: Indices,
    #[values("asc", "desc")] order: &str,
) {
    let mut expected: Vec<&str> = indices
        .docs
        .iter()
        .map(|doc| doc["day"].as_str().unwrap())
        .collect();
    expected.sort_unstable();
    expected.dedup();
    if order == "desc" {
        expected.reverse();
    }
    let shown = days(&indices, "dd.MM.yyyy", order);
    let turned: Vec<String> = shown
        .iter()
        .map(|day| day.rsplit('.').collect::<Vec<_>>().join("-"))
        .collect();
    assert_eq!(turned, expected);
}

/// In OpenSearch these pages never end: the next day shows as the same year.
#[rstest]
fn pages_end_when_days_show_as_the_same_text(indices: Indices) {
    assert_eq!(days(&indices, "yyyy", "asc"), ["2026"; 3]);
}

#[rstest]
#[case::no_date(json!("x"), "failed to parse date field [x] with format [yyyy-MM-dd]: [failed to parse date field [x] with format [yyyy-MM-dd]]")]
#[case::list(json!([1]), "Invalid value for [after.day], expected comparable, got [ArrayList]")]
#[case::object(json!({"a": 1}), "Invalid value for [after.day], expected comparable, got [HashMap]")]
#[case::null(json!(null), "Invalid value for [after.day], expected comparable, got [null]")]
fn an_unreadable_after_is_refused(indices: Indices, #[case] value: Value, #[case] reason: &str) {
    let histogram = json!({"field": "day", "calendar_interval": "day", "format": "yyyy-MM-dd"});
    let sources = json!([{"day": {"date_histogram": histogram}}]);
    let composite = json!({"sources": sources, "after": {"day": value}});
    let body = json!({"aggs": {"found": {"composite": composite}}}).to_string();
    let request = request::search(Some(&json_tree::parse(&body).unwrap()), None, None).unwrap();
    let refused = search::search(&indices.engine.targets("a,b").unwrap(), &request).unwrap_err();
    assert_eq!(refused.detail.unwrap().cause.unwrap().reason, reason);
}

#[rstest]
#[case::false_as_text(json!("false"), json!([true]))]
#[case::true_as_text(json!("true"), json!([]))]
#[case::none(json!(null), json!([false, true]))]
fn booleans_come_after(indices: Indices, #[case] value: Value, #[case] expected: Value) {
    let source = json!({"terms": {"field": "on", "missing_bucket": true}});
    let composite = json!({"sources": [{"on": source}], "after": {"on": value}});
    let page = indices.aggregate(&json!({ "composite": composite }));
    let buckets = page["buckets"].as_array().unwrap().iter();
    let keys: Vec<&Value> = buckets.map(|bucket| &bucket["key"]["on"]).collect();
    assert_eq!(json!(keys), expected);
}

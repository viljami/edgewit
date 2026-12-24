//! What `histogram` and `date_histogram` share: `hard_bounds`, `extended_bounds`, `order` and `offset` (ADR 0225).
//! <https://docs.opensearch.org/3.10/aggregations/bucket/histogram/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{bucket_aggs::answers_to, shapes::index};

/// `body` with the fields of `more`.
pub fn merged(mut body: Value, more: &Value) -> Value {
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    body
}

/// The aggregation `x` of the type `kind` on `field`, with buckets of 5 or a month unless `more` says otherwise.
pub fn on(kind: &str, field: &str, more: &Value) -> Value {
    let given = |name: &str| more[name].is_string();
    let body = match kind {
        "histogram" => json!({"field": field, "interval": 5}),
        _ if given("fixed_interval") || given("interval") => json!({ "field": field }),
        _ => json!({"field": field, "calendar_interval": "month"}),
    };
    json!({"x": {kind: merged(body, more)}})
}

/// What `index` answers to each of `asked`, under the aggregation itself. The index goes afterwards. The query is not
/// `match_all`, with which OpenSearch fails on `hard_bounds` of dates that lack one (`null_pointer_exception`).
pub async fn table(index: String, asked: impl IntoIterator<Item = Value>) -> Value {
    let asked: Vec<(String, Value)> = asked
        .into_iter()
        .map(|aggs| (aggs["x"].to_string(), aggs))
        .collect();
    let named = asked
        .iter()
        .map(|(name, aggs)| (name.as_str(), aggs.clone()));
    let all = json!({"bool": {"must_not": {"ids": {"values": ["no such id"]}}}});
    answers_to(&all, index, named).await
}

async fn readings() -> String {
    let fields = json!({
        "n": {"type": "integer"}, "f": {"type": "double"}, "t": {"type": "date"}, "k": {"type": "keyword"},
        "day": {"type": "date", "format": "dd.MM.yyyy"},
    });
    index(fields, [
        ("0", json!({"n": 1, "f": 1.5, "t": "2020-01-01T05:00:00Z", "k": "a", "day": "01.01.2020"})),
        ("1", json!({"n": [7, 23], "f": 7.25, "t": "2020-01-20", "k": "b"})),
        ("2", json!({"n": 9, "f": -3.5, "t": "2020-03-29T00:30:00Z", "k": "a"})),
        ("3", json!({"k": "d"})),
    ])
    .await
}

#[tokio::test]
async fn hard_bounds_of_numbers() {
    let bounds = [
        json!({}),
        json!({"min": 2, "max": 8}),
        json!({"min": 5}),
        json!({"max": 5}),
        json!({"min": 5, "max": 5}),
        json!({"min": 2.5, "max": 7.5}),
        json!({"min": null, "max": "20"}),
        json!({"min": 100, "max": 200}),
    ];
    let every = ["n", "f"].into_iter().flat_map(|field| {
        bounds
            .iter()
            .map(move |hard| on("histogram", field, &json!({"hard_bounds": hard})))
    });
    let others = [
        json!({"offset": 2, "hard_bounds": {"min": 5, "max": 20}}),
        json!({"missing": 100, "min_doc_count": 1, "hard_bounds": {"min": 10}}),
        json!({"extended_bounds": {"min": 0, "max": 30}, "hard_bounds": {"min": 0, "max": 30}}),
        json!({"extended_bounds": {"min": -5}, "hard_bounds": {"max": 30}}),
        json!({"extended_bounds": {"min": 0, "max": 50}, "hard_bounds": {"min": 0, "max": 30}}),
        json!({"extended_bounds": {"max": 50}, "hard_bounds": {"max": 30}}),
        json!({"extended_bounds": {"min": -5, "max": 30}, "hard_bounds": {"min": 0}}),
    ];
    let others = others.iter().map(|more| on("histogram", "n", more));
    let unknown = [
        on(
            "histogram",
            "t",
            &json!({"interval": 1e9, "hard_bounds": {"max": 1_577_900_000_000_i64}}),
        ),
        on(
            "histogram",
            "none",
            &json!({"extended_bounds": {"min": 0, "max": 10}, "hard_bounds": {"max": 10}}),
        ),
        on(
            "histogram",
            "none",
            &json!({"missing": 7, "hard_bounds": {"min": 0, "max": 4}}),
        ),
    ];
    let asked: Vec<Value> = every.chain(others).chain(unknown).collect();
    assert_json_snapshot!(table(readings().await, asked).await);
}

#[tokio::test]
async fn hard_bounds_of_dates() {
    let month = |field: &str, more: Value| on("date_histogram", field, &more);
    let asked = [
        month("t", json!({"hard_bounds": {}})),
        month(
            "t",
            json!({"hard_bounds": {"min": "2020-01-15", "max": "2020-03-15"}}),
        ),
        month("t", json!({"hard_bounds": {"min": "2020-02-01"}})),
        month("t", json!({"hard_bounds": {"max": "2020-02"}})),
        month(
            "t",
            json!({"hard_bounds": {"min": 1_580_515_200_000_i64, "max": 1_588_291_200_000_i64}}),
        ),
        month(
            "t",
            json!({"hard_bounds": {"min": "2020-01-15||/M", "max": "now"}}),
        ),
        month(
            "t",
            json!({"hard_bounds": {"min": "2020-01-01", "max": "2020-01-01"}}),
        ),
        month(
            "t",
            json!({"hard_bounds": {"min": "2020-01-15", "max": "2020-03-15"}, "offset": "3d"}),
        ),
        month(
            "t",
            json!({"format": "MM/yyyy", "hard_bounds": {"min": "02/2020", "max": "04/2020"}}),
        ),
        month(
            "t",
            json!({"format": "MM/yyyy", "extended_bounds": {"min": "12/2019", "max": "05/2020"}}),
        ),
        month(
            "t",
            json!({"format": "MM/yyyy", "extended_bounds": {"min": "2019-12-01"}}),
        ),
        month(
            "t",
            json!({"extended_bounds": {"min": "2020-01-01||-1M", "max": "2020-04-02"}}),
        ),
        month(
            "t",
            json!({"time_zone": "Europe/Helsinki", "extended_bounds": {"min": "2019-12-31T23:00:00Z", "max": "2020-04-30T23:00:00Z"}}),
        ),
        month(
            "t",
            json!({
                "calendar_interval": "week", "min_doc_count": 1, "time_zone": "America/New_York",
                "hard_bounds": {"min": "2020-01-15", "max": "2020-02-15"},
            }),
        ),
        month(
            "t",
            json!({"missing": "2020-05-05", "offset": "2d", "hard_bounds": {"min": "2020-02-01"}}),
        ),
        month(
            "t",
            json!({"extended_bounds": {"min": "2020-02-01"}, "hard_bounds": {"max": "2020-05-01"}}),
        ),
        month(
            "t",
            json!({"extended_bounds": {"max": "2020-05-01"}, "hard_bounds": {"max": "2020-03-01"}}),
        ),
        month(
            "t",
            json!({"extended_bounds": {"min": "2019-01-01"}, "hard_bounds": {"min": 1_577_836_800_000_i64, "max": null}}),
        ),
        month(
            "t",
            json!({"hard_bounds": {"min": "2020-02-01", "max": "2020-01-01"}}),
        ),
        month(
            "t",
            json!({"extended_bounds": {"min": "2020-02-01", "max": "2020-01-01"}}),
        ),
        month("t", json!({"hard_bounds": {"min": "x"}})),
        month("day", json!({"hard_bounds": {"min": "01.01.2020"}})),
        month("day", json!({"hard_bounds": {"min": "2020-01-01"}})),
        month(
            "n",
            json!({"fixed_interval": "5ms", "hard_bounds": {"min": 0, "max": "20"}}),
        ),
        month(
            "n",
            json!({"fixed_interval": "5ms", "hard_bounds": {"min": "x"}}),
        ),
        month(
            "none",
            json!({"extended_bounds": {"min": "2020-01-01", "max": "2020-02-01"}}),
        ),
        month(
            "none",
            json!({"format": "yyyy", "extended_bounds": {"min": "2020", "max": "2020"}}),
        ),
        month("none", json!({"hard_bounds": {"min": "x"}})),
        json!({"x": {"date_range": {"field": "none", "ranges": [{"from": "2020-01-01"}]}}}),
    ];
    assert_json_snapshot!(table(readings().await, asked).await);
}

#[tokio::test]
async fn bounds_that_are_none() {
    let bounds = [
        json!({"min": 5, "max": 4}),
        json!({"min": "a"}),
        json!({"min": "NaN"}),
        json!({"min": 4, "max": "Infinity"}),
        json!({"min": 1.5}),
        json!({"x": 1}),
        json!({"min": true}),
        json!({"min": [1]}),
        json!(5),
        json!(null),
        json!([]),
        json!("x"),
    ];
    let asked = ["histogram", "date_histogram"]
        .into_iter()
        .flat_map(|kind| {
            let field = if kind == "histogram" { "n" } else { "t" };
            let named = ["hard_bounds", "extended_bounds"].into_iter();
            let bounds = &bounds;
            named.flat_map(move |name| {
                bounds
                    .iter()
                    .map(move |given| on(kind, field, &json!({name: given})))
            })
        });
    // OpenSearch reads a fraction as a bound of numbers, and `5` and `4` as milliseconds.
    assert_json_snapshot!(table(readings().await, asked).await);
}

#[tokio::test]
async fn orders() {
    let orders = [
        json!({"_key": "desc"}),
        json!({"_key": "ASC"}),
        json!({"_count": "desc"}),
        json!({"_count": "asc"}),
        json!({"_term": "desc"}),
        json!({"_time": "desc"}),
        json!({"most": "desc"}),
        json!({"most": "asc"}),
        json!([{"_count": "desc"}, {"_key": "desc"}]),
        json!({"_key": "asc", "_count": "desc"}),
        json!({"nope": "asc"}),
        json!({"most.x": "asc"}),
        json!([]),
        json!({}),
        json!({"_key": "up"}),
        json!({"_key": 1}),
        json!({"_key": {"a": 1}}),
        json!("x"),
        json!(null),
    ];
    let with_most = |mut asked: Value| {
        asked["x"]["aggs"] = json!({"most": {"max": {"field": "f"}}});
        asked
    };
    let kinds = [("histogram", "n"), ("date_histogram", "t")];
    let every = kinds.into_iter().flat_map(|(kind, field)| {
        orders
            .iter()
            .map(move |order| with_most(on(kind, field, &json!({"order": order}))))
    });
    let terms = [
        json!([]),
        json!({}),
        json!({"_key": "asc", "_count": "desc"}),
        json!({"_key": 1}),
        json!("x"),
    ];
    let terms = terms.map(|order| json!({"x": {"terms": {"field": "k", "order": order}}}));
    let shown = [
        on(
            "histogram",
            "n",
            &json!({"order": {"_key": "desc"}, "keyed": true}),
        ),
        on(
            "histogram",
            "n",
            &json!({"order": {"_count": "desc"}, "min_doc_count": 1}),
        ),
        on(
            "histogram",
            "n",
            &json!({"order": {"_count": "asc"}, "extended_bounds": {"min": -10, "max": 40}}),
        ),
    ];
    let piped = [json!({"_key": "desc"}), json!({"_count": "desc"})].map(|order| {
        let mut asked = on("histogram", "n", &json!({"order": order}));
        asked["x"]["aggs"] = json!({
            "sum": {"sum": {"field": "f"}},
            "so_far": {"cumulative_sum": {"buckets_path": "sum"}},
            "change": {"derivative": {"buckets_path": "sum"}},
        });
        asked
    });
    let asked: Vec<Value> = every.chain(terms).chain(shown).chain(piped).collect();
    assert_json_snapshot!(table(readings().await, asked).await);
}

#[tokio::test]
async fn offsets_of_dates() {
    let offsets = [
        json!("1h"),
        json!("+1h"),
        json!("-1h"),
        json!("-10d"),
        json!("45d"),
        json!("0"),
        json!(3_600_000),
        json!(-3_600_000),
        json!(1.5),
        json!("-1"),
        json!("5"),
        json!("1h30m"),
        json!("1.5h"),
        json!("x"),
        json!(""),
        json!(null),
        json!(true),
    ];
    let every = offsets.iter().flat_map(|offset| {
        let day = json!({"fixed_interval": "1d", "min_doc_count": 1, "offset": offset});
        [
            on("date_histogram", "t", &day),
            on("date_histogram", "t", &json!({"offset": offset})),
        ]
    });
    let others = [
        json!({"offset": "6h", "calendar_interval": "day", "time_zone": "Europe/Helsinki", "min_doc_count": 1}),
        json!({"offset": "-1d", "calendar_interval": "week", "min_doc_count": 1}),
        json!({"offset": "3d", "extended_bounds": {"min": "2019-12-05", "max": "2020-05-02"}}),
        json!({"offset": "3d", "fixed_interval": "30d", "extended_bounds": {"min": "2019-12-05"}}),
        json!({"offset": "3d", "keyed": true}),
        json!({"offset": "2h", "interval": "1d", "min_doc_count": 1}),
        json!({"offset": "1h", "order": {"_key": "desc"}, "format": "yyyy-MM-dd HH"}),
    ];
    let others = others.iter().map(|more| on("date_histogram", "t", more));
    let numbers = on(
        "date_histogram",
        "n",
        &json!({"fixed_interval": "5ms", "offset": "2ms"}),
    );
    let mut hits = on("date_histogram", "t", &json!({"offset": "1d"}));
    hits["x"]["aggs"] = json!({"first": {"top_hits": {"_source": false}}});
    let asked: Vec<Value> = every.chain(others).chain([numbers, hits]).collect();
    assert_json_snapshot!(table(readings().await, asked).await);
}

/// The sources of a `composite` take fewer parameters than the aggregations that they are named after.
#[tokio::test]
async fn histograms_in_a_composite() {
    let dates = json!({"field": "t", "calendar_interval": "month"});
    let numbers = json!({"field": "n", "interval": 5});
    let of_dates = [
        json!({"offset": "+3d"}),
        json!({"offset": 86_400_000}),
        json!({"offset": "6h", "calendar_interval": "day", "time_zone": "Europe/Helsinki"}),
        json!({"offset": "x"}),
        json!({"keyed": true}),
        json!({"min_doc_count": 1}),
        json!({"hard_bounds": {"min": 0}}),
        json!({"extended_bounds": {"min": 0}}),
    ];
    let of_numbers = [
        json!({}),
        json!({"offset": 2}),
        json!({"keyed": true}),
        json!({"min_doc_count": 0}),
        json!({"hard_bounds": {"min": 0}}),
        json!({"extended_bounds": {"min": 0}}),
    ];
    let of_terms = [
        json!({}),
        json!({"size": 5}),
        json!({"min_doc_count": 1}),
        json!({"include": "a"}),
    ];
    let sources = of_dates
        .iter()
        .map(|more| json!({"date_histogram": merged(dates.clone(), more)}))
        .chain(
            of_numbers
                .iter()
                .map(|more| json!({"histogram": merged(numbers.clone(), more)})),
        )
        .chain(
            of_terms
                .iter()
                .map(|more| json!({"terms": merged(json!({"field": "k"}), more)})),
        );
    let asked = sources.map(|source| json!({"x": {"composite": {"sources": [{"by": source}]}}}));
    assert_json_snapshot!(table(readings().await, asked).await);
}

/// Enough documents for the ways that Edgewit counts many at once.
#[tokio::test]
async fn frames_around_many_documents() {
    const HOUR: i64 = 3_600_000;
    let first = json!({"n": -1});
    let fields =
        json!({"n": {"type": "integer"}, "t": {"type": "date"}, "few": {"type": "integer"}});
    let name = index(fields, [("first", first)]).await;
    let mut lines = String::new();
    for n in 0..5000_i64 {
        let at = 1_577_836_800_000 + n * HOUR;
        writeln!(
            lines,
            "{{\"index\":{{}}}}\n{}",
            json!({"n": n, "t": at, "few": n * n % 101})
        )
        .unwrap();
    }
    let path = format!("/{name}/_bulk?refresh=true&filter_path=errors");
    assert_eq!(
        crate::call::ok("POST", &path, Some(&lines)).await,
        json!({"errors": false})
    );
    let hard = json!({"min": "2020-02-10", "max": "2020-05-05"});
    let asked = [
        on(
            "histogram",
            "n",
            &json!({"interval": 500, "hard_bounds": {"min": 700, "max": 3100}}),
        ),
        on(
            "histogram",
            "few",
            &json!({"interval": 10, "hard_bounds": {"min": 25, "max": 70}}),
        ),
        on("date_histogram", "t", &json!({"hard_bounds": hard})),
        on(
            "date_histogram",
            "t",
            &json!({"calendar_interval": "week", "hard_bounds": hard, "offset": "1d"}),
        ),
        on(
            "date_histogram",
            "t",
            &json!({"fixed_interval": "20d", "offset": "-7h"}),
        ),
        on("date_histogram", "t", &json!({"offset": "+36h"})),
    ];
    let nested = asked.clone().map(|mut asked| {
        asked["x"]["aggs"] = json!({
            "sum": {"sum": {"field": "few"}},
            "by": {"histogram": {"field": "few", "interval": 50, "hard_bounds": {"max": 60}}},
        });
        asked
    });
    assert_json_snapshot!(table(name, asked.into_iter().chain(nested)).await);
}

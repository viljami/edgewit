//! `histogram` and `date_histogram` over fields of ranges: a document is in every bucket that one of its ranges reaches
//! (ADR 0225). <https://docs.opensearch.org/3.10/mappings/supported-field-types/range/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    histogram_frames::{merged, on, table},
    shapes::index,
};

/// Four documents with ranges, the last of which has no end, and one without.
async fn ranged() -> String {
    let kinds = [
        ("i", "integer_range"),
        ("l", "long_range"),
        ("f", "float_range"),
        ("d", "double_range"),
        ("r", "date_range"),
        ("p", "ip_range"),
    ];
    let mut fields = json!({
        "n": {"type": "integer"}, "k": {"type": "keyword"},
        "days": {"type": "date_range", "format": "dd.MM.yyyy"},
    });
    for (name, kind) in kinds {
        fields[name] = json!({ "type": kind });
    }
    let several = json!([{"gte": 3, "lte": 4}, {"gte": 20, "lte": 31}, {"gte": 4, "lte": 8}]);
    index(fields, [
        ("0", json!({
            "n": 1, "k": "a", "i": {"gte": 1, "lte": 12}, "l": {"gte": -3, "lt": 5}, "f": {"gt": 1, "lt": 5},
            "d": {"gte": 0.5, "lte": 2}, "r": {"gte": "2020-01-10", "lte": "2020-03-05"}, "p": "10.0.0.0/8",
            "days": {"gte": "31.12.2019", "lte": "01.01.2020"},
        })),
        ("1", json!({
            "n": 30, "k": "b", "i": several, "l": several, "f": several, "d": {"gte": 1.25, "lt": 3},
            "r": [{"gte": "2020-02-01T10:00:00Z", "lt": "2020-02-01T20:00:00Z"}, {"gte": "2020-04-01", "lte": "2020-04-02"}],
        })),
        ("2", json!({
            "n": 9, "k": "a", "i": {"gte": 7, "lte": 7}, "d": {"gte": 2, "lte": 2},
            "r": {"gte": "2020-03-28", "lte": "2020-03-30"},
        })),
        ("open", json!({
            "k": "open", "i": {"lte": 2}, "l": {"gte": 28}, "f": {"gte": 28}, "d": {"lt": 0}, "r": {"gte": "2020-04-20"},
        })),
        ("none", json!({"n": 1, "k": "d"})),
    ])
    .await
}

/// Those of `asked` with bounds, which the range without an end needs.
fn bounded(kind: &str, field: &str, more: &Value) -> Value {
    let hard = if kind == "histogram" {
        json!({"min": -10, "max": 40})
    } else {
        json!({"min": "2019-11-01", "max": "2020-06-15"})
    };
    on(kind, field, &merged(json!({ "hard_bounds": hard }), more))
}

#[tokio::test]
async fn numbers() {
    let of_numbers = [
        json!({}),
        json!({"offset": 1}),
        json!({"offset": 2, "hard_bounds": {"min": 5, "max": 20}}),
        json!({"hard_bounds": {"min": 2, "max": 8}}),
        json!({"hard_bounds": {"min": 5, "max": 5}}),
        json!({"hard_bounds": {"min": 100, "max": 120}}),
        json!({"min_doc_count": 2}),
        json!({"keyed": true}),
        json!({"order": {"_count": "desc"}}),
        json!({"extended_bounds": {"min": -10, "max": 40}}),
        json!({"interval": 0.75, "hard_bounds": {"min": 0, "max": 5}}),
    ];
    let asked = ["i", "l", "f", "d"].into_iter().flat_map(|field| {
        of_numbers
            .iter()
            .map(move |more| bounded("histogram", field, more))
    });
    let dates = json!({"interval": 1e10, "hard_bounds": {"min": 1_577_836_800_000_i64, "max": 1_583_020_800_000_i64}});
    let years = merged(dates.clone(), &json!({"format": "yyyy"}));
    let dates = [on("histogram", "r", &dates), on("histogram", "r", &years)];
    assert_json_snapshot!(table(ranged().await, asked.chain(dates)).await);
}

#[tokio::test]
async fn dates() {
    let asked = [
        json!({}),
        json!({"hard_bounds": {"min": "2020-01-15", "max": "2020-03-15"}}),
        json!({"hard_bounds": {"min": "2020-01-01", "max": "2020-01-01"}}),
        json!({"hard_bounds": {"min": "2020-01-15", "max": "2020-03-15"}, "offset": "3d"}),
        json!({"calendar_interval": "week"}),
        json!({"calendar_interval": "week", "time_zone": "America/New_York"}),
        json!({"fixed_interval": "7d", "time_zone": "Europe/Helsinki"}),
        json!({"calendar_interval": "day", "time_zone": "Europe/Helsinki", "hard_bounds": {"min": "2020-03-27", "max": "2020-03-31"}}),
        json!({"calendar_interval": "day", "offset": "6h", "hard_bounds": {"min": "2020-03-27", "max": "2020-03-31"}}),
        json!({"format": "yyyy-MM", "hard_bounds": {"max": "2020-06"}}),
        json!({"calendar_interval": "year", "order": {"_key": "desc"}}),
    ];
    let asked = asked
        .iter()
        .map(|more| bounded("date_histogram", "r", more));
    let days = on(
        "date_histogram",
        "days",
        &json!({"calendar_interval": "day"}),
    );
    assert_json_snapshot!(table(ranged().await, asked.chain([days])).await);
}

#[tokio::test]
async fn inside_and_around() {
    let with = |mut asked: Value, aggs: Value| {
        asked["x"]["aggs"] = aggs;
        asked
    };
    let tens = json!({"hard_bounds": {"min": 0, "max": 30}, "interval": 10});
    let asked = [
        with(
            on("histogram", "i", &tens),
            json!({
                "k": {"terms": {"field": "k"}},
                "sum": {"sum": {"field": "n"}},
                "first": {"top_hits": {"_source": false}},
            }),
        ),
        with(
            on("histogram", "i", &tens),
            json!({"d": {"histogram": {"field": "d", "interval": 1, "hard_bounds": {"min": 0}}}}),
        ),
        with(
            json!({"x": {"terms": {"field": "k"}}}),
            json!({"i": {"histogram": {"field": "i", "interval": 5, "hard_bounds": {"min": 0}}}}),
        ),
        with(
            bounded("date_histogram", "r", &json!({"offset": "3d"})),
            json!({"first": {"top_hits": {"_source": false}}}),
        ),
    ];
    assert_json_snapshot!(table(ranged().await, asked).await);
}

#[tokio::test]
async fn refused() {
    let asked = [
        on("histogram", "p", &json!({})),
        on("histogram", "p", &json!({"missing": "1.1.1.1"})),
        on("histogram", "p", &json!({"format": "0"})),
        on("histogram", "i", &json!({"missing": 4})),
        on("histogram", "i", &json!({"format": "0.0"})),
        json!({"x": {"histogram": {"field": "i"}}}),
        on("date_histogram", "i", &json!({})),
        on("date_histogram", "i", &json!({"format": "yyyy"})),
        on("date_histogram", "p", &json!({})),
        on("date_histogram", "r", &json!({"missing": "2020-01-01"})),
        json!({"x": {"date_histogram": {"field": "i"}}}),
        json!({"x": {"auto_date_histogram": {"field": "r", "buckets": 3}}}),
        json!({"x": {"variable_width_histogram": {"field": "i", "buckets": 3}}}),
        json!({"x": {"composite": {"sources": [{"by": {"histogram": {"field": "i", "interval": 5}}}]}}}),
        json!({"x": {"composite": {"sources": [{"by": {"date_histogram": {"field": "r", "calendar_interval": "month"}}}]}}}),
    ];
    assert_json_snapshot!(table(ranged().await, asked).await);
}

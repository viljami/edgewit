//! `matrix_stats` over several shards, and where its answers differ from OpenSearch's (ADR 0391).

use super::*;

/// Three indices: the last one has no field `b`.
#[fixture]
fn pairs() -> Indices {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), MEMORY);
    engine.recover().unwrap();
    let both = json!({"a": {"type": "double"}, "b": {"type": "long"}, "k": {"type": "keyword"}, "ip": {"type": "ip"}});
    let one = json!({"a": {"type": "double"}});
    for (name, fields, docs) in [
        (
            "x",
            &both,
            vec![
                json!({"a": 1.5, "b": 3}),
                json!({"a": 2.25, "b": 7}),
                json!({"a": -3}),
            ],
        ),
        (
            "y",
            &both,
            vec![json!({"a": 4.5, "b": 2}), json!({"a": 4, "b": 8})],
        ),
        ("z", &one, vec![json!({"a": 4})]),
    ] {
        let mut meta = IndexMeta::new(name).unwrap();
        meta.mappings = Mappings::parse(&json!({ "properties": fields })).unwrap();
        engine.catalog().create(meta).unwrap();
        for (id, doc) in docs.iter().enumerate() {
            let (_, shard) = engine.index_for(name, &id.to_string()).unwrap();
            let source = doc.to_string();
            shard
                .write(&id.to_string(), |_| Ok(Change::Index(source)))
                .unwrap();
        }
        engine.refresh(name).unwrap();
    }
    Indices { _dir: dir, engine }
}

fn of(fields: &Value) -> Value {
    json!({"m": {"matrix_stats": {"fields": fields}}})
}

/// The means, variances, skewness, kurtosis, covariance and correlation of (1.5, 3), (2.25, 7), (4.5, 2) and (4, 8), by
/// the formulas over all of them at once.
#[rstest]
fn shards_add_up(pairs: Indices) {
    let got = pairs.aggregate("x,y", &of(&json!(["a", "b"]))).unwrap();
    assert_eq!(got["m"]["doc_count"], 4);
    let rows = [[1.5, 3.0], [2.25, 7.0], [4.5, 2.0], [4.0, 8.0]];
    let means = [0, 1].map(|at| rows.iter().map(|row: &[f64; 2]| row[at]).sum::<f64>() / 4.0);
    let sum = |powers: [i32; 2]| -> f64 {
        let row = |row: &[f64; 2]| {
            (row[0] - means[0]).powi(powers[0]) * (row[1] - means[1]).powi(powers[1])
        };
        rows.iter().map(row).sum()
    };
    let near = |found: &Value, wanted: f64| {
        let found = found.as_f64().unwrap();
        assert!((found - wanted).abs() < 1e-12, "{found} {wanted}");
    };
    for (at, powers) in [(0, [1, 0]), (1, [0, 1])] {
        let field = &got["m"]["fields"][at];
        let of = |power: i32| sum(powers.map(|one| one * power));
        near(&field["mean"], means[at]);
        near(&field["variance"], of(2) / 3.0);
        near(&field["skewness"], 2.0 * of(3) / of(2).powf(1.5));
        near(&field["kurtosis"], 4.0 * of(4) / of(2).powi(2));
    }
    let of_a = &got["m"]["fields"][0];
    near(&of_a["covariance"]["b"], sum([1, 1]) / 3.0);
    let spread = (sum([2, 0]) * sum([0, 2])).sqrt();
    near(&of_a["correlation"]["b"], sum([1, 1]) / spread);
    assert_eq!(
        got["m"]["fields"][1]["covariance"]["a"],
        of_a["covariance"]["b"]
    );
}

/// A field that no document can have there does not count, but shards must agree on which those are.
#[rstest]
fn shards_have_the_same_fields(pairs: Indices) {
    let refused = pairs.aggregate("x,z", &of(&json!(["a", "b"]))).unwrap_err();
    assert_eq!(root(&refused).kind, ErrorKind::IllegalArgumentException);
    let why = "Cannot merge RunningStats with different fieldNames";
    assert_eq!(root(&refused).reason, why);
    for (expr, field, count) in [("x,z", "a", 4), ("z", "b", 0), ("x,y", "b", 4)] {
        let got = pairs.aggregate(expr, &of(&json!([field, "none"]))).unwrap();
        assert_eq!(got["m"]["doc_count"], count, "{expr} {field}");
    }
}

/// OpenSearch answers a 500 when no document has the fields.
#[rstest]
fn nothing_is_said_of_no_documents(pairs: Indices) {
    let none = json!({"term": {"b": 99}});
    let got = pairs
        .aggregate_of("x", &none, &of(&json!(["a", "b"])))
        .unwrap();
    assert_eq!(got, json!({"m": {"doc_count": 0}}));
}

/// OpenSearch's text names the Java object that reads the field.
#[rstest]
#[case::keyword(json!(["a", "k"]), json!({}), "[k] of type [keyword]")]
#[case::address(json!("ip"), json!({}), "[ip] of type [ip]")]
#[case::a_value_for_no_field(json!(["none"]), json!({"none": 1}), "[none] of type [keyword]")]
fn other_fields_are_refused(
    pairs: Indices,
    #[case] fields: Value,
    #[case] missing: Value,
    #[case] field: &str,
) {
    let asked = json!({"m": {"matrix_stats": {"fields": fields, "missing": missing}}});
    let refused = pairs.aggregate("x", &asked).unwrap_err();
    assert_eq!(
        root(&refused).kind,
        ErrorKind::AggregationExecutionException
    );
    let why = format!("Field {field} is not supported for aggregation [m]");
    assert_eq!(root(&refused).reason, why);
}

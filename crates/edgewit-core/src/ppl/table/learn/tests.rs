use rstest::rstest;
use serde_json::{Value, json};

use super::super::Table;
use crate::{
    mapping::Mappings,
    ppl::{command::Command, field_not_found, parser::parse},
    sql::SqlError,
};

/// Rows of two groups that are far apart, the last of which lacks `b`.
fn table() -> Table {
    let mappings = Mappings::parse(&json!({"properties": {
        "a": {"type": "double"}, "b": {"type": "double"}, "i": {"type": "integer"}, "k": {"type": "keyword"},
        "ts": {"type": "date"}, "o": {"properties": {"x": {"type": "integer"}}}, "score": {"type": "double"},
        "ClusterID": {"type": "integer"},
    }}));
    let rows: Vec<Value> = (0..80)
        .map(|n| {
            let is_far = n % 2 == 1;
            let a = if is_far { 100.0 } else { 1.0 } + f64::from(n % 5) / 4.0;
            let mut row = json!({
                "a": a, "b": a / 2.0, "i": n, "k": if is_far { "y" } else { "x" }, "o": {"x": n}, "score": n, "ClusterID": 7,
                "ts": format!("2026-01-01T00:{:02}:{:02}.5Z", n / 60, n % 60),
            });
            if n == 79 {
                row["b"] = Value::Null;
            }
            row
        })
        .collect();
    Table::of_sources(&mappings.unwrap_or_default(), &rows)
}

fn after(commands: &str) -> Result<Table, SqlError> {
    let query = parse(&format!("source=a | {commands}"));
    let query = query.unwrap_or_else(|error| panic!("{error:?}"));
    table().apply(&query.commands)
}

fn shown(table: &Table) -> Vec<(&str, &'static str)> {
    let columns = table.columns.iter();
    columns
        .map(|column| (column.name.as_str(), column.kind.name()))
        .collect()
}

#[test]
fn each_row_has_its_group() {
    let found =
        after("fields a, b | kmeans centroids=2").unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(
        shown(&found),
        [("a", "double"), ("b", "double"), ("ClusterID", "integer")]
    );
    let rows = found.rows();
    // The row without `b` is left out.
    assert_eq!(rows.len(), 79);
    let group = |row: &Vec<Value>| row[2].clone();
    assert_ne!(group(&rows[0]), group(&rows[1]));
    for (at, row) in rows.iter().enumerate() {
        assert_eq!(group(row), group(&rows[at % 2]), "{at}");
    }
}

#[test]
fn a_command_after_it_knows_its_columns() {
    let found = after("fields a, b | kmeans | stats count() as c by ClusterID | sort c | fields c");

    assert_eq!(
        found.map(|found| found.rows()),
        Ok(vec![vec![json!(39)], vec![json!(40)]])
    );
}

#[rstest]
#[case::rows("fields a | ad", &[("a", "double"), ("score", "double"), ("anomalous", "boolean")])]
#[case::times("fields a, ts | ad time_field='ts'",
    &[("a", "double"), ("ts", "timestamp"), ("score", "double"), ("anomaly_grade", "double")])]
#[case::ml_times("fields ts, a | ml action='trainandpredict' algorithm='rcf' timeField='ts'",
    &[("ts", "timestamp"), ("a", "double"), ("score", "double"), ("anomaly_grade", "double")])]
fn each_row_has_its_score(#[case] commands: &str, #[case] columns: &[(&str, &str)]) {
    let found = after(commands).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(shown(&found), columns);
    let rows = found.rows();
    assert_eq!(rows.len(), 80);
    let at = columns.iter().position(|(name, _)| *name == "score");
    let score = |row: &Vec<Value>| at.and_then(|at| row[at].as_f64());
    assert_eq!(score(&rows[0]), Some(0.0));
    assert!(
        score(&rows[79]).is_some_and(|score| score > 0.0),
        "{rows:?}"
    );
}

#[test]
fn a_threshold_with_a_fraction_counts() {
    let anomalies = |threshold: &str| {
        let query = format!(
            "fields a | ad anomaly_score_threshold={threshold} | where anomalous=true | stats count()"
        );
        after(&query).map(|found| found.rows()[0][0].clone())
    };

    assert_eq!(anomalies("50.5"), Ok(json!(0)));
    // The first 32 rows have no score.
    assert_eq!(anomalies("0.01"), Ok(json!(48)));
}

#[rstest]
#[case::kmeans("fields a, ClusterID | kmeans", 1, 7.0)]
#[case::ad("fields a, score | ad", 1, 79.0)]
fn a_field_keeps_its_values(#[case] commands: &str, #[case] at: usize, #[case] last: f64) {
    let found = after(commands).unwrap_or_else(|error| panic!("{error:?}"));

    let rows = found.rows();
    assert_eq!(rows[79][at].as_f64(), Some(last));
}

#[test]
fn categories_are_learned_apart() {
    let found = after("fields i, k | kmeans | fields i, k, ClusterID");
    let refused = found.map(|found| found.rows());
    let found =
        after("fields i, k | ml action='trainandpredict' algorithm='kmeans' category_field='k'");

    assert_eq!(
        refused.map_err(|error| (error.status, error.details)),
        Err((500, "the value isn't Double type".to_owned()))
    );
    let rows = found.map(|found| found.rows()).unwrap_or_default();
    // Those of the first row's category come first.
    let order: Vec<i64> = rows.iter().filter_map(|row| row[0].as_i64()).collect();
    let expected: Vec<i64> = (0..80).step_by(2).chain((1..80).step_by(2)).collect();
    assert_eq!(order, expected);
    for of_one in rows.chunks(40) {
        // Low and high numbers are in two groups.
        assert_ne!(of_one[0][2], of_one[39][2]);
    }
}

#[rstest]
#[case::kmeans("where a < 0 | fields a, b | kmeans", &["a", "b", "ClusterID"])]
#[case::ad("where a < 0 | fields a | ad", &["a", "score", "anomalous"])]
#[case::a_model("fields a, b | ml action='train' algorithm='kmeans'", &["status", "model_id"])]
#[case::a_task("fields a, b | ml action='train' algorithm='kmeans' async=true", &["task_id", "status"])]
#[case::a_model_that_is_asked("fields a | ml action='predict' algorithm='rcf' modelid='m'", &["a", "score", "anomalous"])]
fn without_rows_there_are_columns(#[case] commands: &str, #[case] columns: &[&str]) {
    let found = after(commands).unwrap_or_else(|error| panic!("{error:?}"));

    let names: Vec<&str> = shown(&found).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, columns);
    assert_eq!(found.rows(), Vec::<Vec<Value>>::new());
}

#[rstest]
#[case::an_object(
    "fields a, o | kmeans",
    400,
    "IllegalArgumentException",
    "The field [o] of the type [STRUCT] is nothing to learn from: choose others with [fields]"
)]
#[case::a_text(
    "fields a, k | ad",
    500,
    "RuntimeException",
    "the value isn't Double type"
)]
#[case::no_time(
    "fields a, ts | ad",
    500,
    "RuntimeException",
    "the value isn't Double type"
)]
#[case::a_whole_number_is_no_time(
    "fields a, i | ad time_field='i'",
    500,
    "MLValidationException",
    "Wrong data type of time field. Should use LONG or STRING, but got INTEGER"
)]
#[case::a_text_that_is_no_time(
    "fields a, k | ad time_field='k'",
    500,
    "MLValidationException",
    "Failed to parse timestamp x"
)]
#[case::no_groups(
    "fields a | kmeans centroids=0",
    400,
    "IllegalArgumentException",
    "Unsupported algorithm: KMEANS: K should be positive."
)]
fn rows_that_cannot_be_used_are_refused(
    #[case] commands: &str,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] details: &str,
) {
    let error = after(commands)
        .err()
        .unwrap_or_else(|| panic!("{commands}"));

    assert_eq!((error.status, error.kind.as_str()), (status, kind));
    assert_eq!(error.details, details);
}

#[rstest]
#[case("fields a | ad category_field='k'", "k")]
#[case("fields a | ad time_field='ts'", "ts")]
fn the_rows_have_the_named_fields(#[case] commands: &str, #[case] name: &str) {
    assert_eq!(after(commands).err(), Some(field_not_found(name)));
}

#[test]
fn the_times_of_a_field_are_read_with_their_fractions() {
    let query = parse("source=a | fields a, ts | ad time_field='ts'");
    let commands = query.map(|query| query.commands).unwrap_or_default();
    let [fields, Command::Learn(learn)] = commands.as_slice() else {
        panic!("{commands:?}")
    };
    let table = table().apply(std::slice::from_ref(fields));

    let (_, groups) = table
        .and_then(|table| table.read_by(learn))
        .unwrap_or_else(|error| panic!("{error:?}"));

    let frame = &groups[0].frame;
    assert_eq!(frame.columns[1], ("ts".to_owned(), "LONG"));
    assert_eq!(frame.rows[1][1].value(), json!(1_767_225_601_500_i64));
}

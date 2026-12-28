use rstest::rstest;

use super::{Made, SqlError, read};

const NOW: &str = "2024-01-02 03:04:05";

/// Rows of `columns` values each, below their names.
fn csv(rows: usize, columns: usize) -> String {
    let line = vec!["a"; columns].join(",");
    vec![line; rows + 1].join("\n")
}

fn json(rows: usize, columns: usize) -> String {
    let fields: Vec<_> = (0..columns).map(|at| format!(r#""a{at}":1"#)).collect();
    let row = format!("{{{}}}", fields.join(","));
    format!("[{}]", vec![row; rows].join(","))
}

fn size(made: Result<Made, SqlError>) -> Result<(usize, usize), String> {
    made.map(|made| (made.rows.len(), made.rows.iter().map(Vec::len).sum()))
        .map_err(|error| error.details)
}

#[rstest]
#[case::csv(csv(2500, 2), false, (2500, 5000))]
// With the time beside them.
#[case::json(json(2500, 2), true, (2500, 7500))]
#[case::columns(json(1, 5000), true, (1, 5001))]
fn as_many_values_as_there_may_be_are_read(
    #[case] data: String,
    #[case] is_json: bool,
    #[case] shown: (usize, usize),
) {
    assert_eq!(size(read(&data, is_json, NOW)), Ok(shown));
}

#[rstest]
#[case::csv(csv(2501, 2), false, "; got 2501 rows x 2 columns = 5002")]
#[case::json(json(2501, 2), true, "; got 2501 rows x 2 columns = 5002")]
#[case::columns(json(1, 5001), true, "")]
fn more_values_are_refused(#[case] data: String, #[case] is_json: bool, #[case] got: &str) {
    let why = format!("makeresults data must not exceed 5000 cells (rows x columns){got}");
    assert_eq!(size(read(&data, is_json, NOW)), Err(why));
}

#[test]
fn a_value_has_at_most_sixty_thousand_signs() {
    let [fits, is_long] = [60_000, 60_001]
        .map(|length| size(read(&format!("a\n{}", "x".repeat(length)), false, NOW)));
    assert_eq!(fits, Ok((1, 1)));
    let why = "makeresults data cell value must not exceed 60000 characters; got 60001";
    assert_eq!(is_long, Err(why.to_owned()));
}

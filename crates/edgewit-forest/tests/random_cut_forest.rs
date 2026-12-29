//! What Random Cut Forest 4.4.0 for Java says of the same rows, set up as OpenSearch 3.10.1 does.
//!
//! Each file in `recorded` starts with how many streams there are, how many rows are looked at together, the decay, the
//! seed, what stands in for missing values and what is ignored. A row has its minute, its values and the score. Every
//! tenth has the threshold and the confidence too, and an anomaly has all that is known of it.

use edgewit_forest::{Anomaly, Detector, Fill, Ignored, Said, Settings};
use rstest::rstest;

fn numbers(text: &str) -> Vec<f64> {
    text.split(',').map(number).collect()
}

fn number(text: &str) -> f64 {
    text.parse()
        .unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn detector(set_up: &str) -> Detector {
    let set_up: Vec<&str> = set_up.split(' ').collect();
    let width = set_up[0].parse().unwrap();
    let ignored = match set_up[5] {
        "-" => Ignored::none(width),
        ignored => {
            let ignored: Vec<Vec<f64>> = ignored.split(';').map(numbers).collect();
            Ignored {
                above: ignored[0].clone(),
                below: ignored[1].clone(),
                above_ratio: ignored[2].clone(),
                below_ratio: ignored[3].clone(),
            }
        }
    };
    Detector::new(Settings {
        width,
        rows: set_up[1].parse().unwrap(),
        decay: number(set_up[2]),
        fill: match set_up[4] {
            "-" => Fill::Previous,
            values => Fill::Values(numbers(values)),
        },
        ignored,
        seed: set_up[3].parse().unwrap(),
        ..Settings::new(width, 1)
    })
}

/// When the row of `minute` ends.
fn time(minute: &str) -> i64 {
    1_700_000_000 + 60 * minute.parse::<i64>().unwrap()
}

fn is_near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-7 * a.abs().max(b.abs()).max(1.0) || a.is_nan() && b.is_nan()
}

fn assert_near(what: &str, row: &str, said: &[f64], recorded: &str) {
    let recorded = numbers(recorded);
    let is_same = said.len() == recorded.len();
    assert!(
        is_same && said.iter().zip(&recorded).all(|(a, b)| is_near(*a, *b)),
        "{what} is {said:?} in {row}"
    );
}

fn assert_said(said: &Said, row: &str) {
    let recorded: Vec<&str> = row.split(' ').collect();
    assert_near("score", row, &[said.score], recorded[2]);
    if recorded.len() > 3 {
        assert_near("threshold", row, &[said.threshold], recorded[3]);
        assert_near("confidence", row, &[said.confidence], recorded[4]);
    }
    let Some(anomaly) = &said.anomaly else {
        assert!(recorded.len() < 6, "no anomaly in {row}");
        return;
    };
    assert!(recorded.len() > 5, "{anomaly:?} in {row}");
    assert_anomaly(anomaly, row, &recorded);
}

fn assert_anomaly(anomaly: &Anomaly, row: &str, recorded: &[&str]) {
    assert_near("grade", row, &[anomaly.grade], recorded[5]);
    let back: usize = recorded[6].trim_start_matches('-').parse().unwrap();
    assert_eq!(anomaly.back, back, "{row}");
    assert_near("values", row, &anomaly.values, recorded[7]);
    match &anomaly.expected {
        Some(expected) => assert_near("expected", row, expected, recorded[8]),
        None => assert_eq!(recorded[8], "-", "{row}"),
    }
    assert_near("parts", row, &anomaly.parts, recorded[9]);
    if back == 0 {
        assert_eq!(anomaly.time, time(recorded[0]), "{row}");
    }
}

macro_rules! recorded {
    ($name:literal) => {
        include_str!(concat!("recorded/", $name, ".txt"))
    };
}

/// A detector kept in the middle and read again goes on as if nothing was.
#[rstest]
#[case::one_stream(recorded!("one_stream"))]
#[case::one_row_at_a_time(recorded!("one_row_at_a_time"))]
#[case::two_streams(recorded!("two_streams"))]
#[case::new_level(recorded!("new_level"))]
#[case::new_level_one_row(recorded!("new_level_one_row"))]
#[case::missing_rows(recorded!("missing_rows"))]
#[case::filled_with_values(recorded!("filled_with_values"))]
#[case::missing_values(recorded!("missing_values"))]
#[case::missing_values_one_row(recorded!("missing_values_one_row"))]
#[case::five_streams_that_forget(recorded!("five_streams_that_forget"))]
#[case::few_values(recorded!("few_values"))]
#[case::always_the_same(recorded!("always_the_same"))]
#[case::six_at_once(recorded!("six_at_once"))]
#[case::nothing_ignored(recorded!("nothing_ignored"))]
#[case::small_changes_ignored(recorded!("small_changes_ignored"))]
#[case::changes_ignored_by_ratio(recorded!("changes_ignored_by_ratio"))]
#[case::runs_of_anomalies(recorded!("runs_of_anomalies"))]
#[case::runs_in_two_streams(recorded!("runs_in_two_streams"))]
#[case::more_runs_in_two_streams(recorded!("more_runs_in_two_streams"))]
#[case::runs_in_three_streams_one_row(recorded!("runs_in_three_streams_one_row"))]
#[case::runs_ignored_by_ratio(recorded!("runs_ignored_by_ratio"))]
fn says_what_java_says(#[case] recorded: &str) {
    let (set_up, rows) = recorded.split_once('\n').unwrap();
    let mut detector = detector(set_up);
    for (at, row) in rows.lines().enumerate() {
        let mut parts = row.split(' ');
        let (minute, values) = (parts.next().unwrap(), parts.next().unwrap());
        assert_said(&detector.next(time(minute), &numbers(values)), row);
        if [5, 200].contains(&at) {
            detector.rest();
            let kept = serde_json::to_string(&detector).unwrap();
            detector = serde_json::from_str(&kept).unwrap();
        }
    }
}

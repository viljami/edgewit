//! What Random Cut Forest 4.4.0 for Java forecasts from the same rows, set up as OpenSearch 3.10.1 does.
//!
//! Each file in `forecasts` starts with how many rows are looked at together, the decay, the seed and how many rows are
//! forecast. A row has its minute, its value, the score and the confidence. Some have the forecast too: its values, what
//! they rarely are above and what they rarely are below.

use edgewit_forest::{Caster, Settings};
use rstest::rstest;

fn numbers(text: &str) -> Vec<f64> {
    text.split(',')
        .map(|number| number.parse().unwrap())
        .collect()
}

fn is_near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-5 * a.abs().max(b.abs()).max(1.0)
}

fn assert_near(what: &str, row: &str, said: &[f64], recorded: &str) {
    let recorded = numbers(recorded);
    assert_eq!(said.len(), recorded.len(), "{what} of {row}");
    for (at, (said, recorded)) in said.iter().zip(&recorded).enumerate() {
        assert!(
            is_near(*said, *recorded),
            "{what} {at} is {said}, not {recorded}, in {row}"
        );
    }
}

fn wide(values: &[f32]) -> Vec<f64> {
    values.iter().map(|value| f64::from(*value)).collect()
}

fn caster(set_up: &str) -> Caster {
    let set_up: Vec<&str> = set_up.split(' ').collect();
    let settings = Settings {
        decay: set_up[1].parse().unwrap(),
        seed: set_up[2].parse().unwrap(),
        ..Settings::new(1, set_up[0].parse().unwrap())
    };
    Caster::new(settings, set_up[3].parse().unwrap())
}

/// A caster kept in the middle and read again goes on as if nothing was.
#[rstest]
#[case::daily(include_str!("forecasts/daily.txt"))]
#[case::spikes(include_str!("forecasts/spikes.txt"))]
#[case::new_level(include_str!("forecasts/new_level.txt"))]
#[case::missing_rows(include_str!("forecasts/missing_rows.txt"))]
#[case::always_the_same(include_str!("forecasts/always_the_same.txt"))]
#[case::growing(include_str!("forecasts/growing.txt"))]
#[case::few_values(include_str!("forecasts/few_values.txt"))]
#[case::far_horizon(include_str!("forecasts/far_horizon.txt"))]
fn says_the_same(#[case] recorded: &str) {
    let (set_up, rows) = recorded.split_once('\n').unwrap();
    let mut caster = caster(set_up);
    for (at, line) in rows.lines().enumerate() {
        let row: Vec<&str> = line.split(' ').collect();
        let short = line.chars().take(60).collect::<String>();
        if at % 70 == 60 {
            caster.rest();
            let kept = serde_json::to_string(&caster).unwrap();
            caster = serde_json::from_str(&kept).unwrap();
        }
        let time = 1_700_000_000 + 60 * row[0].parse::<i64>().unwrap();
        let said = caster.next(time, &numbers(row[1]));
        assert_near("score", &short, &[said.score], row[2]);
        assert_near("confidence", &short, &[said.confidence], row[3]);
        let Some(recorded) = row.get(4..) else {
            continue;
        };
        if recorded.is_empty() {
            continue;
        }
        let Some(ranges) = said.ranges else {
            assert!(
                numbers(recorded[0]).iter().all(|value| *value == 0.0),
                "{short}"
            );
            continue;
        };
        assert_near("value", &short, &wide(&ranges.values), recorded[0]);
        assert_near("upper", &short, &wide(&ranges.upper), recorded[1]);
        assert_near("lower", &short, &wide(&ranges.lower), recorded[2]);
    }
}

#[test]
fn each_of_two_series_has_its_own_forecasts() {
    let mut caster = Caster::new(Settings::new(2, 4), 3);
    let wave = |at: i64| if at % 2 == 0 { 10.0 } else { 30.0 };
    let mut last = None;
    for at in 0..80 {
        let row = [wave(at), 1000.0 + wave(at + 1)];
        last = caster.next(1_700_000_000 + 60 * at, &row).ranges;
    }
    assert_eq!(caster.seen(), 80);
    let ranges = last.expect("forecasts");
    assert_eq!(ranges.values.len(), 6, "2 series, 3 rows ahead");
    for (row, ahead) in ranges.values.chunks(2).zip(80..) {
        assert!((f64::from(row[0]) - wave(ahead)).abs() < 5.0, "{row:?}");
        let second = 1000.0 + wave(ahead + 1);
        assert!((f64::from(row[1]) - second).abs() < 5.0, "{row:?}");
    }
}

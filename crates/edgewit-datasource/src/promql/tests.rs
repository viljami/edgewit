use rstest::rstest;

use super::{Range, Selected};

fn selected(labels: Option<&[(&str, &str)]>) -> Selected {
    let owned = |(name, value): &(&str, &str)| ((*name).to_owned(), (*value).to_owned());
    Selected {
        metric: "pump_pressure".to_owned(),
        labels: labels.map(|labels| labels.iter().map(owned).collect()),
    }
}

#[rstest]
#[case::all(None, "pump_pressure")]
#[case::no_label(Some(&[][..]), "pump_pressure{}")]
#[case::two(Some(&[("job", "north"), ("instance", "a:1")][..]), r#"pump_pressure{job="north" , instance="a:1"}"#)]
#[case::quotes(Some(&[("job", "a\"} or b{c=\"\\\n")][..]), r#"pump_pressure{job="a\"} or b{c=\"\\\n"}"#)]
fn a_metric_is_read_by_its_labels(#[case] labels: Option<&[(&str, &str)]>, #[case] expected: &str) {
    assert_eq!(selected(labels).to_string(), expected);
}

#[rstest]
#[case::both((Some(1000), Some(4600)), 1000, 4600, "14s")]
#[case::start((Some(1000), None), 1000, 4600, "14s")]
#[case::end((None, Some(9000)), 5400, 9000, "14s")]
#[case::none((None, None), 96_400, 100_000, "14s")]
#[case::short((Some(1000), Some(1100)), 1000, 1100, "1s")]
#[case::long((Some(0), Some(86_400)), 0, 86_400, "345s")]
fn a_range_has_at_most_250_steps(
    #[case] ends: (Option<i64>, Option<i64>),
    #[case] start: i64,
    #[case] end: i64,
    #[case] step: &str,
) {
    let range = Range::of(&selected(None), ends, 100_000);
    assert_eq!(
        (range.start, range.end, range.step.as_str()),
        (start, end, step)
    );
}

#[test]
fn groups_are_made_over_time_and_then_over_series() {
    let range = Range::of(&selected(Some(&[])), (Some(0), Some(3600)), 0);
    let by = |names: &[&str]| {
        names
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>()
    };
    let all = range.clone().grouped("avg", &[], "1m".to_owned());
    assert_eq!(all.query, "avg  (avg_over_time(pump_pressure{}[1m]))");
    let each = range.grouped("max", &by(&["job", "instance"]), "30s".to_owned());
    assert_eq!(
        each.pairs(),
        [
            (
                "query",
                "max by(job, instance) (max_over_time(pump_pressure{}[30s]))".to_owned()
            ),
            ("start", "0".to_owned()),
            ("end", "3600".to_owned()),
            ("step", "30s".to_owned())
        ]
    );
    assert_eq!(
        each.to_string(),
        "PrometheusQueryRequest(promQl=max by(job, instance) (max_over_time(pump_pressure{}[30s])), startTime=0, endTime=3600, step=30s)"
    );
}

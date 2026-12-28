use rstest::rstest;

use super::*;

const MS: fn(u64) -> Duration = Duration::from_millis;

/// Why a search that used 60 ms of the processor and 3 KiB in 1.5 s is stopped.
fn reasons(limits: Limits, short: (bool, bool), average: Option<f64>) -> Vec<String> {
    let load = Load {
        cpu: MS(60),
        bytes: 3072,
        elapsed: MS(1500),
    };
    let reasons = limits.reasons(&load, short, average);
    reasons.iter().map(Reason::to_string).collect()
}

/// Limits that the search just reaches.
fn limits() -> Limits {
    Limits {
        cpu: MS(60),
        elapsed: MS(1500),
        bytes: 3072.0,
        variance: 2.0,
    }
}

const HEAP: &str = "heap usage exceeded [3kb >= 3kb]";
const CPU: &str = "cpu usage exceeded [60ms >= 60ms]";
const ELAPSED: &str = "elapsed time exceeded [1.5s >= 1.5s]";

#[rstest]
#[case::nothing_is_short((false, false), Some(1536.0), &[ELAPSED])]
#[case::processor((true, false), Some(1536.0), &[CPU, ELAPSED])]
#[case::memory((false, true), Some(1536.0), &[HEAP, ELAPSED])]
#[case::both((true, true), Some(1536.0), &[HEAP, CPU, ELAPSED])]
#[case::less_than_twice_the_average((true, true), Some(1537.0), &[CPU, ELAPSED])]
#[case::too_few_searches_before((true, true), None, &[CPU, ELAPSED])]
fn a_search_at_its_limits(
    #[case] short: (bool, bool),
    #[case] average: Option<f64>,
    #[case] expected: &[&str],
) {
    assert_eq!(reasons(limits(), short, average), expected);
}

#[test]
fn a_search_below_its_limits_runs_on() {
    let limits = Limits {
        cpu: MS(61),
        elapsed: MS(1501),
        bytes: 3072.5,
        variance: 0.0,
    };
    assert_eq!(reasons(limits, (true, true), Some(1.0)), [""; 0]);
}

#[test]
fn the_limit_of_the_memory_is_shown_in_whole_bytes() {
    let limits = Limits {
        bytes: 1023.9,
        ..limits()
    };
    let reasons = reasons(limits, (false, true), Some(0.0));
    assert_eq!(reasons[0], "heap usage exceeded [3kb >= 1023b]");
}

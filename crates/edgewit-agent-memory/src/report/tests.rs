use rstest::rstest;
use serde_json::{Value, json};

use super::{From, Gone, Report, Words};
use crate::{
    kind::Kind,
    retention::{Defaults, Policy},
};

const DEFAULTS: Defaults = Defaults {
    session_days: 9,
    sessions: -1,
    facts: -1,
    history: -1,
};

fn own() -> Policy {
    let fields = json!({"retention_policy": {"long-term": {"max_count": 2}}});
    Policy::read(fields.as_object().expect("fields")).expect("rules")
}

#[rstest]
#[case::its_own(own(), From::Container, "stored", json!({"long_term": {"max_count": 2}}))]
#[case::those_of_the_cluster(
    Policy::Unset, From::Cluster, "default", json!({"sessions": {"retention_days": 9}})
)]
#[case::none_by_choice(Policy::Never, From::Nobody, "none", json!({}))]
fn whose_rules_hold(
    #[case] own: Policy,
    #[case] from: From,
    #[case] source: &str,
    #[case] policy: Value,
) {
    let report = Report::new("c", &own, DEFAULTS, -1, 7);
    assert_eq!(report.from, from);
    let shown = report.show();
    assert_eq!(shown["policy_source"], source);
    assert_eq!(shown["effective_policy"], policy);
}

#[test]
fn a_report_of_nothing() {
    let nothing = json!({"total": 0, "by_reason": {}});
    let report = Report::new("c", &Policy::Unset, Defaults::default(), 0, 7);
    assert_eq!(report.from, From::Nobody);
    assert_eq!(
        report.show(),
        json!({
            "container_id": "c", "evaluated_at": 7, "policy_source": "none", "effective_policy": {},
            "would_delete": {
                "sessions": nothing, "long_term": nothing, "history": nothing,
                "working_memory": {"total": 0, "by_reason": {"cascade": 0, "ttl": 0, "orphan": 0}},
            },
            "total_would_delete": 0, "pinned_would_skip": 0, "warnings": [],
        })
    );
}

#[test]
fn a_report_of_what_goes() {
    let mut report = Report::new("c", &own(), DEFAULTS, 5, 7);
    let mut gone = Gone::default();
    *gone.of("retention_days") = 1;
    *gone.of("max_count") = 20;
    report.gone.push((Kind::LongTerm, gone));
    report.words = Words {
        cascade: 300,
        ttl: 4000,
        orphan: 50_000,
    };
    report.spared = 6;
    report.warn("careful");
    let shown = report.show();
    assert_eq!(report.total(), 54_321);
    assert_eq!(shown["total_would_delete"], 54_321);
    assert_eq!(shown["pinned_would_skip"], 6);
    assert_eq!(shown["warnings"], json!(["careful"]));
    assert_eq!(shown["effective_policy"]["working_memory_ttl_days"], 5);
    let would = &shown["would_delete"];
    assert_eq!(
        would["long_term"],
        json!({"total": 21, "by_reason": {"retention_days": 1, "max_count": 20}})
    );
    assert_eq!(
        would["working_memory"],
        json!({"total": 54_300, "by_reason": {"cascade": 300, "ttl": 4000, "orphan": 50_000}})
    );
}

#[rstest]
#[case::as_many_as_may_stay(2, &[])]
#[case::more(3, &["pinned count (3) exceeds max_count (2) for long_term — container will grow unbounded"])]
fn pinned_memories_that_are_too_many(#[case] pinned: u64, #[case] warnings: &[&str]) {
    let mut report = Report::new("c", &own(), DEFAULTS, 0, 7);
    report.check_pinned(Kind::LongTerm, pinned, 2);
    assert_eq!(report.warnings, warnings);
}

use edgewit_siem::Refusal;
use serde_json::json;

use super::{MAX_RULES, Monitors, put, touch, users};
use crate::alerting::store::Stored;

fn text() -> (String, String) {
    ("linux".to_owned(), "title: a rule".to_owned())
}

/// What is kept with the detector `d`, which uses the rule `used`.
fn kept() -> Monitors {
    let detector = json!({
        "type": "detector",
        "name": "sign-ins",
        "detector_type": "linux",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"detector_input": {"indices": ["logins"], "custom_rules": [{"id": "used"}]}}],
    });
    let stored = Stored {
        version: 3,
        seq_no: 1,
        monitor: detector,
        user: None,
        owners: None,
    };
    let mut kept = Monitors {
        next: 5,
        ..Monitors::default()
    };
    kept.detectors.insert("d".to_owned(), stored);
    kept
}

#[test]
fn only_a_new_rule_can_be_one_too_many() {
    let mut kept = Monitors::default();
    for id in 0..MAX_RULES {
        assert_eq!(put(&mut kept, &id.to_string(), 1, text()), Ok(()));
    }
    let refused = Err(Refusal::bad("There can be at most 5000 rules"));
    assert_eq!(put(&mut kept, "new", 1, text()), refused);
    assert_eq!(put(&mut kept, "7", 2, text()), Ok(()));
    assert_eq!((kept.rules["7"].version, kept.rules["7"].seq_no), (2, 5000));
    assert_eq!(kept.next, 5001);
}

#[test]
fn a_rule_knows_the_detectors_that_use_it() {
    assert_eq!(users(&kept(), "used"), ["d"]);
    assert!(users(&kept(), "other").is_empty());
}

/// So that the job reads the detector again.
#[test]
fn a_changed_detector_has_a_new_version_and_number() {
    let mut kept = kept();
    let edit = touch(&mut kept, "d", |detector| detector.rules.clear());
    assert_eq!(edit, Ok(()));
    let detector = &kept.detectors["d"];
    assert_eq!((detector.version, detector.seq_no, kept.next), (4, 5, 6));
    assert!(users(&kept, "used").is_empty());
}

use super::*;

/// A monitor every ten seconds that was enabled at 0.
fn stored(seq_no: u64, enabled: bool) -> Stored {
    let monitor = json!({
        "type": "monitor", "name": "errors", "enabled": enabled, "enabled_time": enabled.then_some(0),
        "last_update_time": 0,
        "schedule": {"period": {"interval": 10, "unit": "SECONDS"}},
        "inputs": [{"search": {"indices": ["logs"], "query": {}}}],
        "triggers": [],
    });
    Stored {
        version: 1,
        seq_no,
        monitor,
        user: None,
        owners: None,
    }
}

fn runs(due: &mut HashMap<String, Due>, stored: &Stored, now: i64) -> Option<i64> {
    is_due(due, "m1", (stored, &BTreeMap::new()), now).map(|(_, at)| at)
}

#[test]
fn a_monitor_runs_once_for_each_period() {
    let (mut due, monitor) = (HashMap::new(), stored(1, true));
    assert_eq!(runs(&mut due, &monitor, 12_000), None);
    assert_eq!(runs(&mut due, &monitor, 19_999), None);
    assert_eq!(runs(&mut due, &monitor, 20_000), Some(20_000));
    assert_eq!(runs(&mut due, &monitor, 20_500), None);
    // Periods that went by while nothing looked are not made up for.
    assert_eq!(runs(&mut due, &monitor, 55_000), Some(30_000));
    assert_eq!(runs(&mut due, &monitor, 56_000), None);
}

#[test]
fn a_changed_monitor_runs_as_it_is_now() {
    let mut due = HashMap::new();
    assert_eq!(runs(&mut due, &stored(1, true), 12_000), None);
    assert_eq!(runs(&mut due, &stored(2, false), 21_000), None);
    assert_eq!(runs(&mut due, &stored(3, true), 22_000), None);
    assert_eq!(runs(&mut due, &stored(3, true), 30_000), Some(30_000));
}

#[test]
fn a_monitor_that_cannot_be_read_does_not_run() {
    let mut broken = stored(1, true);
    broken.monitor["schedule"] = Value::Null;
    assert_eq!(runs(&mut HashMap::new(), &broken, 30_000), None);
}

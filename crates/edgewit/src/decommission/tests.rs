use rstest::rstest;

use super::*;

fn zone(value: &str) -> BTreeMap<String, String> {
    BTreeMap::from([("zone".to_owned(), value.to_owned())])
}

fn going(status: Status, until: u64) -> Decommission {
    Decommission {
        attribute: "zone".to_owned(),
        value: "c".to_owned(),
        status,
        request: "r1".to_owned(),
        delay_ms: 50,
        until,
    }
}

/// The nodes drain for the delay from when they stopped voting, and are then out.
#[rstest]
#[case::starts_to_drain(going(Status::Init, 0), Some(going(Status::Draining, 1050)))]
#[case::drains(going(Status::Draining, 1001), None)]
#[case::is_out(going(Status::Draining, 1000), Some(going(Status::Successful, 1000)))]
#[case::stays_out(going(Status::Successful, 0), None)]
fn a_zone_goes_step_by_step(#[case] now: Decommission, #[case] next: Option<Decommission>) {
    assert_eq!(now.next(1000), next);
}

#[test]
fn only_nodes_of_the_zone_go_and_only_at_the_end() {
    let (draining, out) = (going(Status::Draining, 0), going(Status::Successful, 0));
    assert!(draining.covers(&zone("c")) && !draining.cuts(&zone("c")));
    assert!(out.cuts(&zone("c")));
    for other in [zone("a"), BTreeMap::new()] {
        assert!(!out.covers(&other) && !out.cuts(&other));
    }
}

#[test]
fn what_is_out_survives_a_restart_until_it_is_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::load(dir.path()).unwrap();
    assert_eq!(store.get(), None);
    let out = going(Status::Successful, 7);
    store.set(Some(out.clone())).unwrap();

    let other = Store::load(dir.path()).unwrap();
    assert_eq!(other.get(), Some(out.clone()));
    assert_eq!(
        out.shown(),
        json!({"awareness": {"zone": "c"}, "status": "successful", "requestID": "r1"})
    );
    store.set(None).unwrap();
    assert_eq!(other.get(), Some(out));
    other.reload().unwrap();
    assert_eq!(other.get(), None);
}

/// As OpenSearch's status API and messages write them.
#[rstest]
#[case::init(Status::Init, "INIT")]
#[case::draining(Status::Draining, "DRAINING")]
#[case::successful(Status::Successful, "SUCCESSFUL")]
fn a_zone_and_its_status_are_named_as_in_opensearch(#[case] status: Status, #[case] name: &str) {
    assert_eq!(status.to_string(), name);
    assert_eq!(
        going(status, 0).to_string(),
        "DecommissionAttribute{attributeName='zone', attributeValue='c'}"
    );
}

/// Not as if nothing was ever set.
#[test]
fn a_file_that_cannot_be_read_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(FILE)).unwrap();
    assert!(Store::load(dir.path()).is_err());
}

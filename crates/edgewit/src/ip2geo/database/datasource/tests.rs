use rstest::rstest;
use serde_json::json;

use super::{DAY, Datasource, State};
use crate::ip2geo::database::Manifest;

const START: i64 = 1_000 * DAY + 5;

fn manifest(updated_at: i64, hash: &str) -> Manifest {
    Manifest {
        url: String::new(),
        db_name: String::new(),
        sha256_hash: hash.to_owned(),
        valid_for_in_days: Some(30),
        updated_at,
        provider: "example".to_owned(),
    }
}

/// One that is read every three days since `START`, and whose database came a second later.
fn available() -> Datasource {
    let mut source = Datasource::new("places".to_owned(), "https://e".to_owned(), 3, START);
    source.indices = ["one", "two"].map(str::to_owned).into();
    let fields = ["city", "country"].map(str::to_owned);
    source.succeeded("two", &manifest(7, "a"), &fields, (START + 1000, 40));
    source
}

#[test]
fn a_day_has_all_its_milliseconds() {
    let new = Datasource::new("places".to_owned(), "https://e".to_owned(), 1, 0);
    let shown = new.shown(0);
    assert_eq!(shown["next_update_at_in_epoch_millis"], 86_400_000);
}

#[test]
fn it_is_shown_and_kept() {
    let new = Datasource::new("places".to_owned(), "https://e".to_owned(), 3, START);
    let wanted = json!({
        "name": "places", "state": "CREATING", "endpoint": "https://e", "update_interval_in_days": 3,
        "next_update_at_in_epoch_millis": START + 3 * DAY, "database": {}, "update_stats": {},
    });
    assert_eq!(new.shown(START), wanted);

    let source = available();
    let shown = source.shown(START + 4 * DAY);
    assert_eq!(shown["next_update_at_in_epoch_millis"], START + 6 * DAY);
    assert_eq!(shown["state"], "AVAILABLE");
    let database = json!({
        "provider": "example", "sha256_hash": "a", "updated_at_in_epoch_millis": 7, "valid_for_in_days": 30,
        "fields": ["city", "country"],
    });
    assert_eq!(shown["database"], database);
    let stats = json!({
        "last_succeeded_at_in_epoch_millis": START + 1000, "last_processing_time_in_millis": 40,
    });
    assert_eq!(shown["update_stats"], stats);

    let kept = serde_json::to_value(&source).unwrap();
    let schedule = json!({"interval": {"start_time": START, "period": 3, "unit": "Days"}});
    assert_eq!(kept["user_schedule"], schedule);
    assert_eq!(kept["system_schedule"], schedule);
    assert_eq!(kept["enabled_time"], START + 1000);
    assert_eq!(kept["update_enabled"], true);
    assert_eq!(serde_json::from_value::<Datasource>(kept).unwrap(), source);
}

#[test]
fn the_manifest_is_read_at_each_time_of_the_schedule() {
    let mut source = available();
    let end = START + 3 * DAY;
    assert!(!source.is_due(START + 2000));
    assert!(!source.is_due(end - 1));
    assert!(source.is_due(end));
    assert!(source.is_due(end + 5 * DAY));
    source.skipped(end);
    assert!(!source.is_due(end));
    assert!(source.is_due(end + 3 * DAY));
    // A failure waits for the next time too, and the database stays.
    source.failed(end + 3 * DAY + 1);
    assert_eq!(source.state, State::Available);
    assert!(!source.is_due(end + 3 * DAY + 2));
    assert!(source.is_due(end + 6 * DAY));

    source.reschedule(1, end + 6 * DAY);
    assert_eq!(source.user_schedule.days(), 1);
    assert!(!source.is_due(end + 6 * DAY + 1));
    assert!(source.is_due(end + 7 * DAY));
}

#[test]
fn only_one_that_can_have_a_database_is_due() {
    let mut source = Datasource::new("places".to_owned(), String::new(), 3, START);
    assert!(source.is_due(START));
    source.failed(START + 1);
    assert_eq!(source.state, State::CreateFailed);
    assert!(!source.is_due(START + 9 * DAY));
    let mut source = available();
    source.state = State::Deleting;
    assert!(!source.is_due(START + 9 * DAY));
}

#[test]
fn a_database_expires_after_the_last_check() {
    let mut source = available();
    let end = START + 1000 + 30 * DAY;
    assert_eq!(source.expires_at(), Some(end));
    assert!(!source.is_expired(end));
    assert!(source.is_expired(end + 1));
    source.skipped(START + 3 * DAY);
    source.failed(START + 6 * DAY);
    assert_eq!(source.expires_at(), Some(START + 33 * DAY));
    source.database.valid_for_in_days = None;
    assert!(!source.is_expired(i64::MAX));
}

#[rstest]
#[case::same(9, "a", false)]
#[case::older(6, "b", false)]
#[case::of_the_same_time(7, "b", true)]
#[case::newer(9, "b", true)]
fn a_database_is_read_when_it_is_another(
    #[case] at: i64,
    #[case] hash: &str,
    #[case] is_news: bool,
) {
    assert_eq!(available().is_news(&manifest(at, hash)), is_news);
}

#[test]
fn a_new_database_has_the_fields_of_the_old() {
    let fields =
        |names: &[&str]| -> Vec<String> { names.iter().map(|&name| name.to_owned()).collect() };
    let source = available();
    assert_eq!(source.check(&fields(&["country", "zone", "city"])), Ok(()));
    let why = "new fields [[zone, city]] does not contain all old fields [[city, country]]";
    assert_eq!(
        source.check(&fields(&["zone", "city"])),
        Err(why.to_owned())
    );
    let new = Datasource::new("places".to_owned(), String::new(), 3, START);
    assert_eq!(new.check(&fields(&["x"])), Ok(()));
    assert!(new.is_news(&manifest(1, "a")));
}

#[rstest]
#[case(State::Creating, "CREATING")]
#[case(State::Available, "AVAILABLE")]
#[case(State::CreateFailed, "CREATE_FAILED")]
#[case(State::Deleting, "DELETING")]
fn a_state_has_a_name(#[case] state: State, #[case] name: &str) {
    assert_eq!(state.name(), name);
    assert_eq!(json!(state), name);
}

#[test]
fn indices_go_out_of_use() {
    let mut source = available();
    assert_eq!(source.unused(), ["one"]);
    source.current_index = None;
    assert_eq!(source.unused(), ["one", "two"]);
}

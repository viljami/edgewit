use std::{
    fs, io,
    path::Path,
    time::{Duration, Instant},
};

use rstest::rstest;

use super::{FILE, Health, Rules, write};

const RULES: Rules = Rules {
    is_on: true,
    timeout: Duration::from_secs(60),
    slow: Duration::from_secs(5),
};

#[test]
fn a_check_leaves_nothing_behind() {
    let dir = tempfile::tempdir().expect("a directory");
    fs::write(dir.path().join(FILE), "of a check that was cut off").expect("written");
    write(dir.path()).expect("a disk that takes writes");
    assert_eq!(fs::read_dir(dir.path()).expect("read").count(), 0);
}

#[test]
fn a_disk_that_takes_no_file_fails() {
    let dir = tempfile::tempdir().expect("a directory");
    // Neither removed nor replaced by a file.
    fs::create_dir_all(dir.path().join(FILE).join("x")).expect("created");
    assert!(write(dir.path()).is_err());
    assert!(write(&dir.path().join("gone")).is_err());
}

#[rstest]
#[case::well(1, Ok(()), None)]
#[case::slow_but_well(59, Ok(()), None)]
#[case::too_slow(61, Ok(()), Some("health check of [/data] failed, took [6"))]
#[case::refused(
    0,
    Err(io::Error::other("read-only")),
    Some("health check of [/data] failed: read-only")
)]
fn a_check_that_ended_says_how_the_disk_is(
    #[case] secs: u64,
    #[case] result: io::Result<()>,
    #[case] why: Option<&str>,
) {
    let mut health = Health {
        running: Instant::now().checked_sub(Duration::from_secs(secs)),
        failed: None,
    };
    health.ended(Path::new("/data"), result, RULES);
    match (health.why(RULES), why) {
        (Some(told), Some(why)) => assert!(told.starts_with(why), "{told}"),
        (told, why) => assert_eq!(told, why),
    }
    let off = Rules {
        is_on: false,
        ..RULES
    };
    assert_eq!(health.why(off), None);
}

#[test]
fn a_check_that_does_not_end_counts_as_failed() {
    let mut health = Health {
        running: Instant::now().checked_sub(Duration::from_secs(61)),
        failed: None,
    };
    assert_eq!(health.why(RULES), Some("healthy threshold breached"));
    health.ended(Path::new("/data"), Err(io::Error::other("x")), RULES);
    health.running = Some(Instant::now());
    assert!(health.why(RULES).is_some(), "until a check ends well");
    health.ended(Path::new("/data"), Ok(()), RULES);
    assert_eq!(health.why(RULES), None);
}

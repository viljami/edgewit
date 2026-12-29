use std::time::Duration;

use rstest::rstest;

use crate::config::tests::load_env;

const DATA: (&str, &str) = ("EDGEWIT_DATA_DIR", "/tmp/x");

#[rstest]
#[case::edgewits("EDGEWIT_MONITOR__FS__HEALTH__REFRESH_INTERVAL")]
#[case::opensearchs("monitor.fs.health.refresh_interval")]
fn how_often_the_disk_is_checked_comes_from_the_environment(#[case] name: &str) {
    let config = load_env(&[DATA, (name, "5s")]).expect("valid");
    assert_eq!(config.monitor.fs.health.interval(), Duration::from_secs(5));
    for wrong in ["0", "-1", "often"] {
        let error = load_env(&[DATA, (name, wrong)]).expect_err("no time");
        let expected = format!(
            "invalid config: monitor.fs.health.refresh_interval (from {name}) = \"{wrong}\": must be a time of at \
             least 1ms, such as 60s"
        );
        assert_eq!(error.to_string(), expected);
    }
}

#[test]
fn it_is_checked_every_minute() {
    let config = load_env(&[DATA]).expect("valid");
    assert_eq!(config.monitor.fs.health.interval(), Duration::from_secs(60));
}

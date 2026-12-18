use std::time::Duration;

use super::*;

#[test]
fn the_delay_doubles_from_100_ms_up_to_30_s() {
    let mut backoff = Backoff::default();
    let delays: Vec<Duration> = (0..11).map(|_| backoff.next_delay()).collect();
    let millis: Vec<u128> = delays.iter().map(Duration::as_millis).collect();
    assert_eq!(
        millis,
        [
            100, 200, 400, 800, 1600, 3200, 6400, 12800, 25600, 30000, 30000
        ]
    );
}

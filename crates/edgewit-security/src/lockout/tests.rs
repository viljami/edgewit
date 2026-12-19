use std::{
    net::{IpAddr, Ipv4Addr},
    time::{Duration, Instant},
};

use super::{ALLOWED_TRIES, BLOCK_EXPIRY, Lockout, MAX_TRACKED, TIME_WINDOW};

const CLIENT: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
const OTHER: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2));

/// `ALLOWED_TRIES` failures of `client` at `at`; whether the last one blocked it.
fn fail_all(lockout: &Lockout, client: IpAddr, at: Instant) -> bool {
    (0..ALLOWED_TRIES)
        .map(|_| lockout.fail(client, at))
        .last()
        .unwrap_or(false)
}

#[test]
fn the_allowed_tries_block_only_that_client() {
    let (lockout, now) = (Lockout::default(), Instant::now());
    for _ in 1..ALLOWED_TRIES {
        assert!(!lockout.fail(CLIENT, now));
    }
    assert!(!lockout.is_blocked(CLIENT, now));
    assert!(lockout.fail(CLIENT, now));
    assert!(lockout.is_blocked(CLIENT, now));
    assert!(!lockout.is_blocked(OTHER, now));
}

#[test]
fn a_block_ends_after_its_expiry() {
    let (lockout, now) = (Lockout::default(), Instant::now());
    assert!(fail_all(&lockout, CLIENT, now));
    let almost = now + BLOCK_EXPIRY.saturating_sub(Duration::from_millis(1));
    assert!(lockout.is_blocked(CLIENT, almost));
    assert!(!lockout.is_blocked(CLIENT, now + BLOCK_EXPIRY));
    // A failure after the block starts a new count.
    assert!(!lockout.fail(CLIENT, now + BLOCK_EXPIRY));
    assert!(!lockout.is_blocked(CLIENT, now + BLOCK_EXPIRY));
}

#[test]
fn failures_older_than_the_window_do_not_count() {
    let (lockout, now) = (Lockout::default(), Instant::now());
    for _ in 1..ALLOWED_TRIES {
        lockout.fail(CLIENT, now);
    }
    assert!(!lockout.fail(CLIENT, now + TIME_WINDOW));
    assert!(!lockout.is_blocked(CLIENT, now + TIME_WINDOW));
}

#[test]
fn a_full_table_forgets_before_it_grows() {
    let (lockout, now) = (Lockout::default(), Instant::now());
    for n in 0..MAX_TRACKED {
        let n = u32::try_from(n).expect("fits");
        lockout.fail(IpAddr::V4(Ipv4Addr::from(n)), now);
    }
    assert_eq!(lockout.tracked(), MAX_TRACKED);
    lockout.fail(CLIENT, now + Duration::from_secs(1));
    assert_eq!(lockout.tracked(), MAX_TRACKED);
    // Once their window has passed, every old entry goes at once.
    lockout.fail(OTHER, now + TIME_WINDOW);
    assert_eq!(lockout.tracked(), 2);
}

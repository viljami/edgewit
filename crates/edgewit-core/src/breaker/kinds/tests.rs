use super::{Breaker, Held, Stats};
use crate::error::IndexError;

/// The refusal's text and its numbers.
fn refused(held: Result<Held, IndexError>) -> (String, Vec<String>) {
    let error = held.expect_err("refused");
    let metadata = error
        .metadata()
        .iter()
        .map(|(_, value)| value.clone())
        .collect();
    (error.reason, metadata)
}

#[test]
fn what_is_kept_counts_as_often_as_the_overhead_says() {
    static BREAKER: Breaker = Breaker::new("bodies", 2.0);
    BREAKER.set(Some(4096), 2.0);
    let first = BREAKER.hold(1000, "one").expect("room");
    let (reason, numbers) = refused(BREAKER.hold(1100, "two"));
    let expected = "[bodies] Data too large, data for [two] would be [4200/4.1kb], which is larger than the limit of \
                    [4096/4kb]";
    assert_eq!(reason, expected);
    assert_eq!(numbers, ["4200", "4096", "TRANSIENT"]);
    assert!(BREAKER.hold(1048, "just as much").is_ok());
    drop(first);
    assert!(BREAKER.hold(1100, "two").is_ok());
    let stats = Stats {
        name: "bodies",
        limit: Some(4096),
        used: 0,
        overhead: 2.0,
        refused: 1,
    };
    assert_eq!(BREAKER.stats(), stats);
    assert_eq!(BREAKER.room(), 2048);
}

#[test]
fn a_limit_of_0_refuses_what_keeps_nothing() {
    static BREAKER: Breaker = Breaker::new("bodies", 1.0);
    BREAKER.set(Some(0), 0.0);
    let (reason, _) = refused(BREAKER.hold(0, "x"));
    assert!(reason.contains("would be [0/0b], which is larger than the limit of [0/0b]"));
    assert_eq!(BREAKER.count(5).bytes, 5, "counted all the same");
}

#[test]
fn without_a_limit_everything_has_room() {
    static BREAKER: Breaker = Breaker::new("bodies", 1.0);
    let held = BREAKER.hold(1 << 50, "x").expect("room");
    BREAKER.set(None, 1000.0);
    let more = BREAKER.hold(1 << 50, "x").expect("room");
    let stats = BREAKER.stats();
    assert_eq!((stats.limit, stats.used), (None, held.bytes + more.bytes));
}

#[test]
fn what_is_refused_takes_no_room_from_others() {
    static BREAKER: Breaker = Breaker::new("bodies", 1.0);
    BREAKER.set(Some(1000), 1.0);
    std::thread::scope(|scope| {
        let refused = scope.spawn(|| (0..20_000).all(|_| BREAKER.hold(1001, "too large").is_err()));
        let small = scope.spawn(|| (0..200_000).all(|_| BREAKER.hold(10, "small").is_ok()));
        assert!(
            small.join().expect("no panic"),
            "refused with the large one"
        );
        assert!(refused.join().expect("no panic"));
    });
    assert_eq!(BREAKER.stats().used, 0);
}

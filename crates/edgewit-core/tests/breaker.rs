//! The memory limit of searches. The limit is the process's, so this file holds one test and runs alone.

use edgewit_core::{
    breaker::{Charge, grew, set_limit, stats, tripped},
    error::ErrorKind,
};

#[test]
fn a_search_past_the_limit_is_refused_and_gives_its_memory_back() {
    set_limit(4 << 20);
    let charge = Charge::new();
    grew(3 << 20);
    assert!(!tripped());
    assert_eq!(charge.check("a"), Ok(()));
    assert_eq!(stats(), (4 << 20, 3 << 20, 0));

    grew(2 << 20);
    assert!(tripped(), "it stops growing before the next check");
    let error = charge.check("a").expect_err("past the limit");
    assert_eq!(error.kind, ErrorKind::CircuitBreakingException);
    assert_eq!(
        error.reason,
        "[request] Data too large, data for [a] would be [5242880/5mb], which is larger than the limit of \
         [4194304/4mb]"
    );
    assert_eq!(stats(), (4 << 20, 5 << 20, 1));

    drop(charge);
    assert!(!tripped());
    assert_eq!(stats(), (4 << 20, 0, 1));

    // The next search has the whole limit again.
    let next = Charge::new();
    grew(4 << 20);
    assert_eq!(next.check("b"), Ok(()));
}

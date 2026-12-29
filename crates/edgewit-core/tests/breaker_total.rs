//! What all breakers count together has a limit too. It is the process's, so this file holds one test and runs alone.

use edgewit_core::breaker::{
    Charge, grew, hold,
    kinds::{FIELDDATA, IN_FLIGHT, REQUEST, set_total, stats},
};

#[test]
fn all_breakers_share_a_limit() {
    set_total(Some(10_000));
    REQUEST.set(None, 1.0);
    let body = IN_FLIGHT.hold(3000, "<http_request>").expect("6,000 count");
    let _columns = FIELDDATA.hold(1000, "words").expect("1,030 count");
    let _hits = hold(1000, "hits").expect("8,030 together");

    let refused = IN_FLIGHT.hold(1000, "<http_request>").expect_err("10,030");
    let expected = "[parent] Data too large, data for [<http_request>] would be [10030/9.7kb], which is larger than the \
                    limit of [10000/9.7kb], usages [request=1000/1000b, fielddata=1030/1kb, \
                    in_flight_requests=8000/7.8kb]";
    assert_eq!(refused.reason, expected);
    assert_eq!(stats().map(|breaker| breaker.refused), [0, 0, 0, 1]);

    let search = Charge::new();
    grew(3000);
    let refused = search.check("aggregations").expect_err("11,030");
    assert!(
        refused.reason.starts_with("[parent] "),
        "{}",
        refused.reason
    );
    drop(search);
    drop(body);
    let search = Charge::new();
    grew(3000);
    assert_eq!(search.check("aggregations"), Ok(()));
    assert_eq!(stats()[3].used, 5030);

    REQUEST.set(Some(4000), 2.0);
    let refused = search.check("aggregations").expect_err("8,000");
    assert!(
        refused.reason.starts_with("[request] "),
        "{}",
        refused.reason
    );
}

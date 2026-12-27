use super::*;

#[test]
fn as_many_searches_run_as_the_limit_says() {
    let (mut permits, now) = (Permits::default(), Instant::now());
    let first = permits.take("a", 2, now, None).expect("a place");
    let second = permits.take("a", 2, now, None).expect("a place");
    assert_ne!(first, second);
    assert_eq!(permits.take("a", 2, now, None), None);
    assert!(
        permits.take("b", 1, now, None).is_some(),
        "others have their own"
    );
    permits.give("a", first);
    permits.give("a", first);
    assert!(permits.take("a", 2, now, None).is_some());
    assert_eq!(permits.take("a", 2, now, None), None);
}

#[test]
fn nothing_runs_without_a_limit() {
    assert_eq!(Permits::default().take("a", 0, Instant::now(), None), None);
}

#[test]
fn nothing_is_kept_of_those_who_run_nothing() {
    let mut permits = Permits::default();
    let number = permits.take("a", 1, Instant::now(), None).expect("a place");
    permits.give("a", number);
    assert!(permits.running.is_empty());
}

#[test]
fn a_search_whose_node_is_silent_ends_to_count() {
    let (mut permits, now) = (Permits::default(), Instant::now());
    let later = now + LEASE;
    let number = permits.take("a", 1, now, Some(later)).expect("a place");
    assert_eq!(permits.take("a", 1, now, None), None);
    permits.renew("a", number, later + LEASE);
    assert_eq!(permits.take("a", 1, later, None), None);
    assert!(permits.take("a", 1, later + LEASE, None).is_some());
}

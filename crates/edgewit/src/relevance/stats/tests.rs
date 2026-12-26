use super::*;

#[test]
fn the_last_five_full_minutes_count() {
    let mut count = Count::default();
    for at in [0, 3 * MINUTE, 4 * MINUTE, 4 * MINUTE + 1, 9 * MINUTE] {
        count.add(at);
    }
    let shown = count.shown(9 * MINUTE + 5);
    assert_eq!(shown["value"], 5);
    assert_eq!(shown["trailing_interval_value"], 2);
    assert_eq!(shown["minutes_since_last_event"], 0);
    assert_eq!(count.minutes.len(), 2);
    let shown = count.shown(14 * MINUTE);
    assert_eq!(shown["trailing_interval_value"], 1);
    assert_eq!(shown["minutes_since_last_event"], 5);
}

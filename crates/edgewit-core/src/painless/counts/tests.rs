use super::*;

/// What `context` has compiled and dropped.
fn of(context: For) -> (u64, u64) {
    let shown = by_context();
    let contexts = shown["contexts"].as_array().unwrap();
    let one = contexts
        .iter()
        .find(|one| one["context"] == context.name())
        .unwrap();
    let number = |name: &str| one[name].as_u64().unwrap();
    (number("compilations"), number("cache_evictions"))
}

/// No other test compiles for this context with these texts, but others may compile at the same time: counts only grow.
#[test]
fn a_compiled_script_and_one_that_made_room_are_counted() {
    let before = of(For::Token);
    let whole = |shown: &Value| shown["compilations"].as_u64().unwrap();
    let all = whole(&sum());
    compiled(For::Token);
    compiled(For::Token);
    evicted(For::Token);
    let after = of(For::Token);
    assert!(after.0 >= before.0 + 2, "{before:?} {after:?}");
    assert!(after.1 > before.1, "{before:?} {after:?}");
    assert!(whole(&sum()) >= all + 2);
}

#[test]
fn every_context_is_listed_by_its_name() {
    let shown = by_context();
    let names = shown["contexts"].as_array().unwrap().iter();
    let names: Vec<_> = names.map(|one| one["context"].as_str().unwrap()).collect();
    assert_eq!(names.len(), For::ALL.len());
    assert!(names.is_sorted());
}

use serde_json::{Value, json};

use super::{Kept, STEP, refused, size_sent};
use crate::{
    breaker,
    error::{ErrorKind, IndexError},
    sql::expression::Dialect,
};

#[test]
fn a_refusal_is_told_as_the_language_tells_it() {
    let refusal = |dialect| {
        let error = IndexError::of(ErrorKind::CircuitBreakingException, "too large");
        let error = refused(error, dialect);
        (error.status, error.kind, error.reason)
    };
    let kind = "CircuitBreakingException".to_owned();

    assert_eq!(
        refusal(Dialect::Sql),
        (
            429,
            kind.clone(),
            "Error occurred in OpenSearch engine: too large".to_owned()
        )
    );
    assert_eq!(refusal(Dialect::Ppl), (429, kind, "too large".to_owned()));
}

#[test]
fn what_is_kept_is_counted_step_by_step() {
    let mut kept = Kept::default();
    let mut grow = |bytes| {
        let grown = kept.grew(bytes, "rows", Dialect::Sql);
        assert_eq!(grown, Ok(()));
        (kept.held.len(), kept.rest)
    };

    assert_eq!(grow(STEP - 1), (0, STEP - 1));
    assert_eq!(grow(1), (1, 0));
    assert_eq!(grow(10), (1, 10));
    assert_eq!(grow(3 * STEP), (2, 0));
}

#[test]
fn rows_count_with_their_text() {
    let rows: [Vec<Value>; 2] = [vec![json!("a"), json!(1)], vec![json!(null)]];

    let each = [json!("a"), json!(1), json!(null)];
    assert_eq!(
        size_sent(&rows),
        each.iter().map(breaker::size_sent).sum::<usize>()
    );
}

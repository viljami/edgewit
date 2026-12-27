//! What the rows of a join keep, and that matching them ends when nobody waits.

use serde_json::{Value, json};

use super::{MOST, columns};
use crate::{
    breaker,
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Context, Dialect, Key},
        join::{Join, Rows},
        parser::select_of,
    },
    stop::{Signal, listening},
};

/// The join of two tables of one text each.
fn join(on: &str) -> Join {
    let schemas = ["a", "b"].map(|name| columns(&[(name, FieldType::Keyword)]));
    let select = select_of(&format!("SELECT a FROM t JOIN u ON {on}"));
    match Join::new(&select, schemas.into(), (Context::new(Dialect::Sql), MOST)) {
        Ok(join) => join,
        Err(error) => panic!("{error:?}"),
    }
}

/// `count` rows of one text.
fn same(count: usize) -> Vec<Vec<Value>> {
    vec![vec![json!("xyz")]; count]
}

#[test]
fn the_rows_and_their_places_and_keys_are_counted() {
    let join = join("a = b");
    let place = size_of::<u32>();
    let mut rows = Rows::default();

    assert_eq!(join.keep(&mut rows, &same(2)), Ok(()));
    let row = size_of::<Vec<Value>>() + breaker::size_of(&json!("xyz"));
    assert_eq!(rows.kept.rest, 2 * row);

    let kept = join
        .matched(Rows::default(), same(1))
        .and_then(|rows| join.matched(rows, same(1)))
        .map(|rows| rows.kept.rest);
    let key = Key::Text("xyz".to_owned()).size();
    let entry = 2 * (size_of::<Vec<Key>>() + size_of::<Vec<u32>>()) + key;
    assert_eq!(kept, Ok(place + entry + 2 * place));
}

#[test]
fn many_pairs_are_not_matched_when_nobody_waits() {
    let join = join("a < b");
    let signal = Signal::default();
    signal.stop();
    let matched = |right: usize| -> Result<(), SqlError> {
        listening(&signal, || {
            let rows = join.matched(Rows::default(), same(100))?;
            join.matched(rows, same(right)).map(drop)
        })
    };

    assert_eq!(matched(40), Ok(()));
    let refused = matched(41).map_err(|error| error.status);
    assert_eq!(refused, Err(429));
}

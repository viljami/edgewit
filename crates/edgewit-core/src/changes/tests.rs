//! The change feed's cursor (ADR 0074): one position per shard, with a horizon while a read is paged.

use rstest::rstest;

use super::{Cursor, Position};

fn at(seq_no: u64, horizon: Option<u64>) -> Position {
    Position { seq_no, horizon }
}

#[rstest]
#[case::left_out(None, 2, vec![at(0, None), at(0, None)])]
#[case::one_shard(Some("42"), 1, vec![at(42, None)])]
#[case::paged(Some("3,4~9"), 2, vec![at(3, None), at(4, Some(9))])]
#[case::horizon_not_ahead(Some("4~4,5~2"), 2, vec![at(4, None), at(5, None)])]
fn a_cursor_parses_one_position_per_shard(
    #[case] text: Option<&str>,
    #[case] shards: u32,
    #[case] expected: Vec<Position>,
) {
    let cursor = Cursor::parse(text, shards).expect("parses");

    assert_eq!(cursor.0, expected);
}

#[rstest]
#[case::too_few("1", 2)]
#[case::too_many("1,2", 1)]
#[case::not_a_number("x", 1)]
#[case::negative("-1", 1)]
#[case::empty_entry("1,", 2)]
#[case::bad_horizon("1~", 1)]
#[case::two_horizons("1~2~3", 1)]
fn a_bad_cursor_is_an_illegal_argument(#[case] text: &str, #[case] shards: u32) {
    let error = Cursor::parse(Some(text), shards).expect_err("refused");

    assert_eq!(
        error.kind,
        crate::error::ErrorKind::IllegalArgumentException
    );
}

#[rstest]
#[case::plain(vec![at(5, None)], "5")]
#[case::shards(vec![at(5, None), at(0, None), at(7, Some(12))], "5,0,7~12")]
fn a_cursor_renders_as_it_parses(#[case] positions: Vec<Position>, #[case] text: &str) {
    let cursor = Cursor(positions);

    assert_eq!(cursor.to_string(), text);
    let shards = u32::try_from(cursor.0.len()).expect("shards");
    assert_eq!(Cursor::parse(Some(text), shards).expect("parses"), cursor);
}

#[rstest]
#[case::from_zero_holds_nothing(at(0, None), 50_000, false)]
#[case::plain_needs_its_own_deletes(at(7, None), 8, true)]
#[case::plain_at_the_oldest(at(8, None), 8, false)]
#[case::horizon_lifts_the_need(at(3, Some(9)), 9, false)]
#[case::horizon_still_needed(at(3, Some(9)), 10, true)]
fn a_position_expires_when_it_needs_forgotten_deletes(
    #[case] position: Position,
    #[case] oldest_kept: u64,
    #[case] expired: bool,
) {
    assert_eq!(position.expired(oldest_kept), expired);
}

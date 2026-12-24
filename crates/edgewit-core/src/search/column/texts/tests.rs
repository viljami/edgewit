use std::ops::RangeBounds;

use rstest::rstest;
use serde_json::{Value, json};
use tantivy::{DocSet, TERMINATED};

use super::*;
use crate::search::column::{scan::ColumnScan, tests::segment};

/// Texts in and around the bounds of the cases: one starts with another, and some are not ASCII.
const TEXTS: [&str; 8] = ["", "a", "ab", "b", "b\u{1}", "ba", "c", "é"];

/// The texts of document `n`: none, one, or with `several` two.
fn texts(n: usize, several: bool) -> Vec<&'static str> {
    match n % 9 {
        8 => Vec::new(),
        place if several => vec![TEXTS[place], TEXTS[n / 9 % 8]],
        place => vec![TEXTS[place]],
    }
}

#[rstest]
#[case::between(Bound::Included("ab"), Bound::Excluded("ba"))]
#[case::after(Bound::Excluded("b"), Bound::Unbounded)]
#[case::up_to(Bound::Unbounded, Bound::Included("b"))]
#[case::unknown_bounds(Bound::Excluded("aa"), Bound::Included("bb"))]
#[case::one(Bound::Included("b"), Bound::Included("b"))]
#[case::none(Bound::Excluded("b"), Bound::Excluded("b"))]
#[case::upside_down(Bound::Included("c"), Bound::Included("a"))]
#[case::past_the_last(Bound::Included("z"), Bound::Unbounded)]
#[case::all(Bound::Unbounded, Bound::Unbounded)]
fn ranges_of_texts_find_their_documents(
    #[case] lower: Bound<&str>,
    #[case] upper: Bound<&str>,
    #[values(false, true)] several: bool,
) {
    // A z would be past every bound but the open ones, and é is after it.
    let within = |text: &&str| RangeBounds::<str>::contains(&(lower, upper), *text);
    let docs = 5_000;
    let values = (0..docs).map(|n| json!({"k": texts(n, several)}));
    let segment = segment(values.collect::<Vec<Value>>().into_iter());
    let test = Test::Text(lower.map(str::to_owned), upper.map(str::to_owned));

    let columns = Columns::open(&segment, "k").unwrap();
    assert!(matches!(
        in_segment(&columns, test.clone()),
        Test::OrdsFrom(_)
    ));
    let mut scan = ColumnScan::new(columns, test, None, segment.max_doc(), 1.0);

    let expected = (0..docs).filter(|n| texts(*n, several).iter().any(within));
    for doc in expected {
        assert_eq!(scan.doc(), DocId::try_from(doc).unwrap());
        // Every other document is sought, which looks at one alone.
        if doc % 2 == 0 {
            scan.advance();
        } else {
            scan.seek(scan.doc() + 1);
        }
    }
    assert_eq!(scan.doc(), TERMINATED);
}

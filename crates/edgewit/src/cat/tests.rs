//! The `_cat/indices` column selection and text table.

use axum::body::to_bytes;
use rstest::rstest;

use super::{COLUMNS, columns, text};

#[rstest]
#[case::all(None, &COLUMNS[..])]
#[case::selected_in_given_order(Some("pri,index"), &["pri", "index"][..])]
fn h_selects_columns(#[case] h: Option<&str>, #[case] expected: &[&str]) {
    assert_eq!(columns(h).expect("known columns"), expected);
}

#[test]
fn unknown_column_is_refused() {
    let refused = columns(Some("index,bogus")).expect_err("an unknown column");
    assert_eq!(
        refused.body()["error"]["reason"],
        "Edgewit does not support _cat/indices column [bogus]"
    );
}

async fn body(header: bool) -> String {
    let rows = vec![
        vec!["logs".to_owned(), "1".to_owned()],
        vec!["metrics-long".to_owned(), "1".to_owned()],
    ];
    let response = text(&["index", "pri"], &rows, header);
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn text_pads_columns_and_ends_every_line() {
    assert_eq!(body(false).await, "logs         1\nmetrics-long 1\n");
}

#[tokio::test]
async fn text_header_comes_first_with_v() {
    assert_eq!(
        body(true).await,
        "index        pri\nlogs         1\nmetrics-long 1\n"
    );
}

//! The `_cat/indices` column selection and text table.

use std::sync::Arc;

use axum::body::to_bytes;
use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
};
use rstest::rstest;

use super::{COLUMNS, columns, row, text};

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

#[rstest]
#[case::deleted(|engine: &Engine| drop(engine.delete_indices("logs").unwrap()), None)]
#[case::closed(|engine: &Engine| drop(engine.close("logs").unwrap()), Some(true))]
#[case::still_there(|_: &Engine| (), Some(false))]
fn an_index_that_goes_while_it_is_listed_is_left_out(
    #[case] change: fn(&Engine),
    #[case] closed: Option<bool>,
) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15_000_000);
    engine.recover().unwrap();
    let listed = IndexMeta::new("logs").unwrap();
    engine.catalog().create(listed.clone()).unwrap();
    change(&engine);

    let row = row(&engine, listed, true).unwrap();

    assert_eq!(row.map(|row| row.meta.closed), closed);
}

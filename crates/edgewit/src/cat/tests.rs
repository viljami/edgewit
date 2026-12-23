//! The rows of `_cat/indices`.

use std::sync::Arc;

use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
};
use rstest::rstest;

use super::row;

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

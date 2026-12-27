//! Warming up the vectors of an index (ADR 0363): reading them once, so that the system has them in memory when a query
//! compares them.

use std::{collections::BTreeSet, hint::black_box};

use tantivy::{
    SegmentReader,
    columnar::{ColumnValues, DynamicColumn},
};

use super::{Engine, copies::Ran};
use crate::{
    catalog::IndexMeta,
    error::IndexError,
    fields,
    mapping::FieldType,
    store::{NORMS, vectors::sketch_path},
};

/// Of so many numbers one is read. A number takes 64 bits in the worst case and a page of memory 4 KiB, so no page is
/// passed over.
const STEP: usize = 256;

impl Engine {
    /// Reads the vectors in every copy this node holds of the indices that `expr` names.
    ///
    /// # Errors
    ///
    /// Those of [`Engine::on_copies`]. A copy that cannot be read is in [`Ran::failed`].
    pub fn warm_vectors(&self, expr: &str) -> Result<Ran, IndexError> {
        let indices = self.open_indices(expr)?;
        let paths: BTreeSet<String> = indices.iter().flat_map(paths).collect();
        self.on_copies(expr, |shard| {
            let searcher = shard.searcher();
            for reader in searcher.segment_readers() {
                for path in &paths {
                    warm(reader, path).map_err(std::io::Error::other)?;
                }
            }
            Ok(())
        })
    }
}

/// Where the vectors of `meta` are, and what is compared before them.
fn paths(meta: &IndexMeta) -> Vec<String> {
    let mut paths = Vec::new();
    for path in fields::leaves(&meta.mappings) {
        if let Some(FieldType::Knn(field)) = fields::lookup(&meta.mappings, &path) {
            if field.is_sketched() {
                paths.push(sketch_path(&path));
            }
            paths.push(path);
        }
    }
    paths
}

/// Reads the column at `path`, and tells how many of its numbers were looked at.
fn warm(reader: &SegmentReader, path: &str) -> tantivy::Result<usize> {
    let mut read = 0;
    let columns = reader.fast_fields();
    for handle in columns.dynamic_column_handles(&format!("{NORMS}.{path}"))? {
        read += match handle.open()? {
            DynamicColumn::U64(column) => touch(&*column.values),
            DynamicColumn::I64(column) => touch(&*column.values),
            _ => 0,
        };
    }
    Ok(read)
}

fn touch<T: PartialOrd + 'static>(values: &dyn ColumnValues<T>) -> usize {
    let looked_at = (0..values.num_vals()).step_by(STEP);
    let mut read = 0;
    for at in looked_at {
        let _ = black_box(values.get_val(at));
        read += 1;
    }
    read
}

#[cfg(test)]
mod tests;

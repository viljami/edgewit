//! `terms` with `"value_type": "bitmap"`: the numbers of a field that are in a Roaring bitmap (ADR 0501), such as the ids that a
//! user saved. The bitmap comes with the request, or from a document that a lookup names.
//! <https://docs.opensearch.org/3.10/query-dsl/term/terms/#bitmap-filtering>

use std::{
    fmt,
    hash::{DefaultHasher, Hash, Hasher},
    sync::Arc,
};

use edgewit_bitmap::{Bitmap, Unreadable};
use serde_json::json;
use tantivy::query::EmptyQuery;

use super::{
    column::{Num, Test},
    compile::{Compiled, Context, access::searched, column, numbers_equal, terms},
    describe::presence,
    uncreated,
};
use crate::{
    error::{ErrorKind, IndexError, Thrown},
    fields,
    mapping::{FieldType, Mappings},
};

/// Up to this many numbers are looked up one by one. For more, the values of the documents are read.
const FEW: u64 = 1024;

/// The documents whose `field` has a number of a bitmap.
#[derive(Debug, Clone, PartialEq)]
pub struct InBitmap {
    pub field: String,
    pub bytes: Bytes,
    pub boost: f32,
}

/// A bitmap as it is stored.
#[derive(Clone, PartialEq, Eq)]
pub struct Bytes(pub Arc<[u8]>);

/// Short, as a bitmap may have megabytes, and another one for other bytes, as clauses are told apart by this.
impl fmt::Debug for Bytes {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut hasher = DefaultHasher::new();
        self.0.hash(&mut hasher);
        write!(to, "{} bytes {:x}", self.0.len(), hasher.finish())
    }
}

impl InBitmap {
    /// The query as Lucene shows it.
    pub(super) fn described(&self, mappings: &Mappings) -> String {
        let kind = match fields::lookup(mappings, &self.field) {
            Some(FieldType::Integer) => "BitmapIndexQuery",
            Some(FieldType::Long) => "Bitmap64IndexQuery",
            _ => return presence::nothing(),
        };
        format!("{kind}(field={})", self.field)
    }

    /// The numbers for `field`, the type of the query's own; `None` for one that has no whole numbers.
    ///
    /// # Errors
    ///
    /// OpenSearch's `query_shard_exception` for a kind of number that takes no bitmaps, and for bytes that are none.
    pub fn numbers(
        &self,
        ctx: &Context<'_>,
        field: &FieldType,
    ) -> Result<Option<Arc<Bitmap>>, IndexError> {
        let (read, named, ended) = match field {
            FieldType::Integer => {
                let read = Bitmap::of_ints(&self.bytes.0);
                (read, "bitmap", "BufferUnderflowException")
            }
            FieldType::Long => {
                let read = Bitmap::of_longs(&self.bytes.0);
                (read, "64-bit bitmap", "EOFException")
            }
            FieldType::Short
            | FieldType::Byte
            | FieldType::Double
            | FieldType::Float
            | FieldType::HalfFloat
            | FieldType::UnsignedLong => {
                let name = field.name();
                let why =
                    format!("Field [{name}] of type [{name}] does not support bitmap queries");
                return Err(uncreated::refused(ctx, why));
            }
            _ => return Ok(None),
        };
        let numbers = read.map_err(|why| {
            let cause = match why {
                Unreadable::Cut => IndexError::of(ErrorKind::Thrown(Thrown::of(ended)), ""),
                Unreadable::Wrong(why) => {
                    let why = format!("org.roaringbitmap.InvalidRoaringFormat: {why}");
                    IndexError::of(ErrorKind::IoException, why)
                }
            };
            let why = format!("Failed to deserialize the {named}.");
            uncreated::by(ctx, IndexError::illegal_argument(why).with_caused_by(cause))
        })?;
        Ok(Some(Arc::new(numbers)))
    }
}

/// `query` for tantivy.
///
/// # Errors
///
/// Those of [`InBitmap::numbers`], and what a `terms` says of a bitmap on a field without numbers.
pub(super) fn compile(ctx: &Context<'_>, query: &InBitmap) -> Result<Compiled, IndexError> {
    let (path, boost) = (&query.field, query.boost);
    let Some(field) = searched(ctx, path)? else {
        return Ok(Box::new(EmptyQuery));
    };
    let Some(numbers) = query.numbers(ctx, field)? else {
        // What Java shows of the bytes, less where they are in memory.
        let shown = json!("org.opensearch.core.common.bytes.BytesArray");
        return terms(ctx, path, &[shown], boost);
    };
    Ok(match numbers.len() {
        0 => Box::new(EmptyQuery),
        1..=FEW => numbers_equal(ctx, path, numbers.iter().map(Num::Int).collect(), boost),
        _ => column(path, Test::In(numbers), boost),
    })
}

#[cfg(test)]
mod tests;

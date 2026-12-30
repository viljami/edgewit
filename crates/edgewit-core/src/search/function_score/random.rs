//! `random_score`: a number from 0 to 1 for each document, the same again with a `seed`.

use std::{collections::HashMap, sync::Arc};

use tantivy::{
    DocId, DocSet, SegmentReader, TERMINATED, TantivyDocument,
    index::SegmentId,
    query::Explanation,
    schema::{Field, IndexRecordOption, Value},
    store::StoreReader,
};

use super::leaf::Values;
use crate::{
    aggs::render::java_double,
    date_math,
    error::IndexError,
    fields::{self, ID, SEQ_NO},
    java_hash,
    json_tree::{Field as Param, Kind},
    mapping::FieldType,
    moment::Unit,
    search::{
        bm25::f32_of,
        column::{Columns, Num},
        compile::{Context, text},
        slice::murmur3,
        uncreated,
    },
};

pub const NAME: &str = "random_score";
/// Blocks of stored documents kept decompressed: the matches come in order.
const BLOCKS: usize = 1;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Random {
    seed: Option<i32>,
    pub field: Option<String>,
}

/// Parses `{"seed": 10, "field": "_seq_no"}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a seed that is no whole number or text.
pub fn parse(params: &[Param]) -> Result<Random, IndexError> {
    let mut random = Random::default();
    for param in params {
        let refused = |kinds: &str| {
            let why = format!(
                "{NAME} seed must be an {kinds}, not '{}'",
                param.value.token()
            );
            IndexError::parsing(why, param.value.pos)
        };
        match (param.name.as_str(), &param.value.kind) {
            (_, Kind::Array(_) | Kind::Object(_) | Kind::Null) | ("_name", _) => {}
            ("seed", Kind::Number(number)) => {
                let seed = number.as_i64();
                random.seed = Some(hash(seed.ok_or_else(|| refused("int, long or string"))?));
            }
            ("seed", Kind::String(seed)) => random.seed = Some(java_hash::hash(seed)),
            ("seed", _) => return Err(refused("int/long or string")),
            ("field", _) => random.field = Some(text(&param.value.to_value())),
            (name, _) => {
                return Err(IndexError::parsing(
                    format!("{NAME} query does not support [{name}]"),
                    param.value.pos,
                ));
            }
        }
    }
    Ok(random)
}

/// A whole number as the seed: itself, or Java's `Long.hashCode` of one that takes more than 32 bits.
fn hash(n: i64) -> i32 {
    i32::try_from(n).unwrap_or_else(|_| long_hash(n))
}

fn long_hash(n: i64) -> i32 {
    let bytes = (n ^ (n.cast_unsigned() >> 32).cast_signed()).to_le_bytes();
    i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// HPPC's `BitMixer.mix(int, int)`.
pub fn mix(key: i32, seed: i32) -> i32 {
    let mut k = (key ^ seed).cast_unsigned();
    k = (k ^ (k >> 16)).wrapping_mul(0x85eb_ca6b);
    k = (k ^ (k >> 13)).wrapping_mul(0xc2b2_ae35);
    (k ^ (k >> 16)).cast_signed()
}

/// The number from 0 to 1 that a hash stands for.
pub fn share(hash: i32) -> f64 {
    f64::from(hash & 0x00ff_ffff) / f64::from(1 << 24)
}

/// `random_score` on a shard.
#[derive(Debug, Clone)]
pub struct OnShard {
    seed: i32,
    salted: i32,
    by: By,
}

/// What of a document its number comes from.
#[derive(Debug, Clone)]
enum By {
    /// Its place on the shard: where each segment's first document is.
    Place(Arc<HashMap<SegmentId, u32>>),
    Id(Field),
    Value(String, FieldType),
    SeqNo,
}

impl Random {
    /// The function on the shard of `ctx`: without a seed, one that differs with the time.
    ///
    /// # Errors
    ///
    /// OpenSearch's `query_shard_exception` for a field that is not mapped or has no values to read.
    pub fn on(&self, ctx: &Context<'_>) -> Result<OnShard, IndexError> {
        let failed = |why: &str| uncreated::refused(ctx, why);
        let by = match (self.seed, self.field.as_deref()) {
            (None, _) => {
                let mut bases = HashMap::new();
                let mut next = 0;
                for reader in ctx.searcher.segment_readers() {
                    bases.insert(reader.segment_id(), next);
                    next += reader.max_doc();
                }
                By::Place(Arc::new(bases))
            }
            (_, None | Some(ID)) => By::Id(ctx.schema.id),
            (_, Some(SEQ_NO)) => By::SeqNo,
            (_, Some(field)) => match fields::with_doc_values(ctx.mappings, field) {
                Ok(Some(kind)) => By::Value(ctx.column(field).to_owned(), kind.clone()),
                Ok(None) => {
                    return Err(failed(&format!(
                        "Field [{field}] is not mapped on [[{}/{}]] and cannot be used as a source of random numbers.",
                        ctx.index, ctx.uuid
                    )));
                }
                Err(error) => return Err(failed(&error.reason)),
            },
        };
        let seed = self.seed.unwrap_or_else(|| {
            date_math::reads_now();
            long_hash(ctx.now)
        });
        let shard = i32::try_from(ctx.shard).unwrap_or(0);
        let salt = java_hash::hash(ctx.index).wrapping_shl(10) | shard;
        Ok(OnShard {
            seed,
            salted: mix(seed, salt),
            by,
        })
    }
}

/// `random_score` on a segment.
pub enum OnSegment {
    Place(u32),
    /// The hash of each document's `_id`.
    Ids(HashMap<DocId, i32>),
    Values(Columns),
    /// The stored documents, and their `_seq_no`.
    SeqNos(StoreReader, Field),
}

impl OnShard {
    /// Whether the number comes from a value of a field.
    pub fn is_of_values(&self) -> bool {
        matches!(self.by, By::Value(..))
    }

    pub fn open(&self, values: &Values<'_>) -> tantivy::Result<Option<OnSegment>> {
        Ok(match (&self.by, values) {
            (By::Value(path, field), _) => values
                .in_millis(path, Unit::of(field))?
                .map(OnSegment::Values),
            (By::Place(bases), Values::Documents(reader)) => {
                let base = bases.get(&reader.segment_id());
                Some(OnSegment::Place(base.copied().unwrap_or(0)))
            }
            (By::Id(field), Values::Documents(reader)) => {
                Some(OnSegment::Ids(self.ids(reader, *field)?))
            }
            (By::SeqNo, Values::Documents(reader)) => Some(OnSegment::SeqNos(
                reader.get_store_reader(BLOCKS)?,
                reader.schema().get_field(SEQ_NO)?,
            )),
            (_, Values::Objects(..)) => None,
        })
    }

    fn ids(&self, reader: &SegmentReader, field: Field) -> tantivy::Result<HashMap<DocId, i32>> {
        let index = reader.inverted_index(field)?;
        let mut terms = index.terms().stream()?;
        let mut hashes = HashMap::new();
        while terms.advance() {
            let hash = self.of_bytes(terms.key());
            let mut postings =
                index.read_postings_from_terminfo(terms.value(), IndexRecordOption::Basic)?;
            let mut doc = postings.doc();
            while doc != TERMINATED {
                hashes.insert(doc, hash);
                doc = postings.advance();
            }
        }
        Ok(hashes)
    }

    fn of_bytes(&self, bytes: &[u8]) -> i32 {
        murmur3(bytes, self.salted.cast_unsigned())
    }

    /// What the function gives `doc`.
    ///
    /// # Errors
    ///
    /// Those of reading the index.
    pub fn score(&self, segment: &OnSegment, doc: DocId) -> tantivy::Result<f64> {
        let hash = match segment {
            OnSegment::Place(base) => mix((base + doc).cast_signed(), self.salted),
            OnSegment::Ids(hashes) => hashes.get(&doc).copied().unwrap_or(self.salted),
            OnSegment::Values(columns) => self
                .first(columns, doc)
                .map_or(self.salted, |value| self.of_bytes(value.as_bytes())),
            OnSegment::SeqNos(store, field) => store
                .get::<TantivyDocument>(doc)?
                .get_first(*field)
                .and_then(|seq_no| seq_no.as_u64())
                .map_or(self.salted, |n| self.of_bytes(n.to_string().as_bytes())),
        };
        Ok(share(hash))
    }

    /// The first of the values of `doc` as texts, which OpenSearch sorts as such.
    fn first(&self, columns: &Columns, doc: DocId) -> Option<String> {
        let is_float = matches!(
            self.by,
            By::Value(
                _,
                FieldType::Double
                    | FieldType::Float
                    | FieldType::HalfFloat
                    | FieldType::ScaledFloat(_)
            )
        );
        let numbers = columns.numbers(doc).map(|number| match number {
            Num::Int(n) if !is_float => n.to_string(),
            Num::Big(n) => n.to_string(),
            number => java_double(number.as_f64()),
        });
        let flags = columns.bools(doc).map(|flag| u8::from(flag).to_string());
        numbers.chain(flags).chain(columns.texts(doc)).min()
    }

    /// The function as `_explain` shows it.
    pub fn explain(&self, score: f64, name: &str) -> Explanation {
        let field = match &self.by {
            By::Place(_) => "null",
            By::Id(_) => ID,
            By::Value(path, _) => path,
            By::SeqNo => SEQ_NO,
        };
        Explanation::new_with_string(
            format!(
                "random score function (seed: {}, field: {field}{name})",
                self.seed
            ),
            f32_of(score),
        )
    }
}

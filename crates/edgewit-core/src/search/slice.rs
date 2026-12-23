//! `slice` (ADR 0096): a scroll or point in time split into `max` parts read separately, as OpenSearch's
//! `SliceBuilder` splits it. A shard is in a slice whole, or splits its documents by the hash of their `_id` (or of a
//! numeric `field`), with OpenSearch's hashes, so each document is in the slice OpenSearch puts it in.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/scroll/>

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use tantivy::{
    BitSet, DocId, DocSet, Score, SegmentReader, TERMINATED,
    query::{
        BitSetDocSet, BooleanQuery, ConstScoreQuery, ConstScorer, EmptyQuery, EnableScoring,
        Explanation, Occur, Query as TantivyQuery, Scorer, Weight,
    },
    schema::{Field, IndexRecordOption},
};

use super::{
    column::{Columns, Num},
    compile::{Compiled, Context},
};
use crate::stop::Pace;
use crate::{
    error::IndexError,
    fields,
    json_tree::{Field as JsonField, Kind},
    mapping::FieldType,
};

/// The field slices split by unless `field` names another.
const ID: &str = "_id";
/// The seed of OpenSearch's `TermsSliceQuery`.
const SEED: u32 = 7919;

/// A `slice`: part `id` of `max`, by `field`. An unset `id` or `max` is -1, as in OpenSearch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice {
    pub id: i64,
    pub max: i64,
    pub field: String,
}

/// Parses a `slice` object, with OpenSearch's checks.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown key or a bad `id`, `max` or `field`.
pub fn parse(node: &JsonField) -> Result<Slice, IndexError> {
    let Some(params) = node.value.fields() else {
        return Err(IndexError::parsing(
            format!(
                "[slice] {} doesn't support values of type: {}",
                node.name,
                node.value.token()
            ),
            node.value.pos,
        ));
    };
    let mut slice = Slice {
        id: -1,
        max: -1,
        field: ID.to_owned(),
    };
    let failed = |param: &JsonField, reason: &str| {
        let mut error = IndexError::x_content(
            param.value.pos,
            "slice",
            &format!("failed to parse field [{}]", param.name),
            None,
        );
        error.detail = Some(Box::new(crate::error::Detail {
            caused_by: Some(IndexError::illegal_argument(reason)),
            ..crate::error::Detail::default()
        }));
        error
    };
    for param in params {
        match param.name.as_str() {
            "id" => {
                slice.id = number(param)?;
                if slice.id < 0 {
                    return Err(failed(param, "id must be greater than or equal to 0"));
                }
                if slice.max != -1 && slice.id >= slice.max {
                    return Err(failed(param, "max must be greater than id"));
                }
            }
            "max" => {
                slice.max = number(param)?;
                if slice.max <= 1 {
                    return Err(failed(param, "max must be greater than 1"));
                }
                if slice.id != -1 && slice.id >= slice.max {
                    return Err(failed(param, "max must be greater than id"));
                }
            }
            "field" => {
                param
                    .value
                    .as_str()
                    .unwrap_or_default()
                    .clone_into(&mut slice.field);
                if slice.field.is_empty() {
                    return Err(failed(param, "field name is null or empty"));
                }
            }
            name => {
                return Err(IndexError::x_content(
                    param.pos,
                    "slice",
                    &format!("unknown field [{name}]"),
                    None,
                ));
            }
        }
    }
    Ok(slice)
}

fn number(param: &JsonField) -> Result<i64, IndexError> {
    let value = match &param.value.kind {
        Kind::String(text) => text.parse().ok(),
        _ => param.value.to_value().as_i64(),
    };
    value.ok_or_else(|| {
        IndexError::x_content(
            param.value.pos,
            "slice",
            &format!("failed to parse field [{}]", param.name),
            None,
        )
    })
}

/// `query` limited to the documents of `slice` on shard `shard` of an index of `shards` shards.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for a `field` that is not mapped or has no numeric values.
pub fn restrict(
    query: Compiled,
    slice: Option<&Slice>,
    ctx: &Context<'_>,
    (shard, shards): (u32, u32),
) -> Result<Compiled, IndexError> {
    let Some(slice) = slice else {
        return Ok(query);
    };
    let by = if slice.field == ID {
        By::Id(ctx.schema.id)
    } else {
        match fields::lookup(ctx.mappings, &slice.field) {
            None => {
                return Err(IndexError::illegal_argument(format!(
                    "field {} not found",
                    slice.field
                )));
            }
            Some(
                FieldType::Long
                | FieldType::Integer
                | FieldType::Short
                | FieldType::Byte
                | FieldType::UnsignedLong
                | FieldType::Double
                | FieldType::Float
                | FieldType::HalfFloat
                | FieldType::ScaledFloat(_)
                | FieldType::Date(_)
                | FieldType::DateNanos(_),
            ) if ctx.mappings.has_doc_values(&slice.field) => By::Number(slice.field.clone()),
            Some(_) => {
                return Err(IndexError::illegal_argument(format!(
                    "cannot load numeric doc values on {}",
                    slice.field
                )));
            }
        }
    };
    let part: Compiled = match on_shard(slice.id, slice.max, i64::from(shard), i64::from(shards)) {
        Part::None => Box::new(EmptyQuery),
        Part::All => return Ok(query),
        Part::Docs(id, max) => Box::new(SliceQuery { by, id, max }),
    };
    Ok(Box::new(BooleanQuery::new(vec![
        (Occur::Must, query),
        (Occur::Must, Box::new(ConstScoreQuery::new(part, 0.0))),
    ])))
}

/// What a shard holds of a slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    None,
    All,
    /// Its documents whose hash is part `id` of `max`.
    Docs(i64, i64),
}

/// OpenSearch's `SliceBuilder.toFilter` choice for shard `shard` of `shards`.
fn on_shard(id: i64, max: i64, shard: i64, shards: i64) -> Part {
    if shards == 1 {
        return Part::Docs(id, max);
    }
    if max >= shards {
        let target = id % shards;
        if target != shard {
            return Part::None;
        }
        let mut in_shard = max / shards;
        if max % shards > target {
            in_shard += 1;
        }
        if in_shard == 1 {
            return Part::All;
        }
        return Part::Docs(id / shards, in_shard);
    }
    if shard % max == id {
        Part::All
    } else {
        Part::None
    }
}

#[derive(Debug, Clone)]
enum By {
    Id(Field),
    Number(String),
}

/// The documents whose `_id` (or numeric field) hashes into part `id` of `max`.
#[derive(Debug, Clone)]
struct SliceQuery {
    by: By,
    id: i64,
    max: i64,
}

impl TantivyQuery for SliceQuery {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

impl SliceQuery {
    fn contains(&self, value: i64) -> bool {
        floor_mod(value, self.max) == self.id
    }

    fn docs(&self, reader: &SegmentReader) -> tantivy::Result<BitSet> {
        let mut docs = BitSet::with_max_value(reader.max_doc());
        let mut pace = Pace::default();
        match &self.by {
            By::Id(field) => {
                let index = reader.inverted_index(*field)?;
                let mut terms = index.terms().stream()?;
                while !pace.late() && terms.advance() {
                    let id = String::from_utf8_lossy(terms.key());
                    if !self.contains(i64::from(murmur3(&encode_id(&id), SEED))) {
                        continue;
                    }
                    let mut postings = index
                        .read_postings_from_terminfo(terms.value(), IndexRecordOption::Basic)?;
                    let mut doc = postings.doc();
                    while doc != TERMINATED {
                        docs.insert(doc);
                        doc = postings.advance();
                    }
                }
            }
            By::Number(path) => {
                let columns = Columns::open(reader, path)?;
                for doc in 0..reader.max_doc() {
                    if pace.late() {
                        break;
                    }
                    let mut values = columns.numbers(doc).peekable();
                    let matched = if values.peek().is_none() {
                        self.contains(0)
                    } else {
                        values.any(|value| self.contains(i64::from(mix(sortable(value)))))
                    };
                    if matched {
                        docs.insert(doc);
                    }
                }
            }
        }
        Ok(docs)
    }
}

impl Weight for SliceQuery {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(ConstScorer::new(
            BitSetDocSet::from(self.docs(reader)?),
            boost,
        )))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let matched = self.docs(reader)?.contains(doc);
        Ok(Explanation::new(
            "the document is in the slice",
            if matched { 1.0 } else { 0.0 },
        ))
    }
}

/// Java's `Math.floorMod`.
fn floor_mod(value: i64, max: i64) -> i64 {
    if max == 0 {
        return 0;
    }
    let rest = value % max;
    if rest != 0 && (rest ^ max) < 0 {
        rest + max
    } else {
        rest
    }
}

/// A number as OpenSearch's doc values hold it: a whole number as itself, a floating one as its sortable bits.
fn sortable(value: Num) -> i64 {
    match value {
        Num::Int(n) => n,
        Num::Big(n) => n.cast_signed(),
        Num::Float(f) => {
            let bits = i64::from_ne_bytes(f.to_bits().to_ne_bytes());
            bits ^ ((bits >> 63) & i64::MAX)
        }
    }
}

/// HPPC's `BitMixer.mix(long)`, which OpenSearch's `DocValuesSliceQuery` hashes values with.
fn mix(value: i64) -> i32 {
    let mut z = u64::from_ne_bytes(value.to_ne_bytes());
    z = (z ^ (z >> 32)).wrapping_mul(0x4cd6_944c_5cc2_0b6d);
    z = (z ^ (z >> 29)).wrapping_mul(0xfc12_c5b1_9d32_59e9);
    z ^= z >> 32;
    // The low 32 bits, as Java's `(int)` cast keeps them.
    let bytes = z.to_le_bytes();
    i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// Lucene's `StringHelper.murmurhash3_x86_32`.
pub(crate) fn murmur3(data: &[u8], seed: u32) -> i32 {
    const C1: u32 = 0xcc9e_2d51;
    const C2: u32 = 0x1b87_3593;
    let mix_k = |k: u32| k.wrapping_mul(C1).rotate_left(15).wrapping_mul(C2);
    let mut h = seed;
    let mut blocks = data.chunks_exact(4);
    for block in &mut blocks {
        let k = u32::from_le_bytes([block[0], block[1], block[2], block[3]]);
        h = (h ^ mix_k(k))
            .rotate_left(13)
            .wrapping_mul(5)
            .wrapping_add(0xe654_6b64);
    }
    let tail = blocks.remainder();
    if !tail.is_empty() {
        let k = tail
            .iter()
            .rev()
            .fold(0_u32, |k, byte| (k << 8) | u32::from(*byte));
        h ^= mix_k(k);
    }
    h ^= u32::try_from(data.len()).unwrap_or(u32::MAX);
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    i32::from_ne_bytes(h.to_ne_bytes())
}

/// The bytes OpenSearch indexes an `_id` as (`Uid.encodeId`): digits packed two to a byte, URL-safe base64
/// decoded, anything else as UTF-8, each marked so that they cannot collide.
fn encode_id(id: &str) -> Vec<u8> {
    if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) {
        let digits = id.as_bytes();
        let mut out = vec![0xfe];
        for pair in digits.chunks(2) {
            let high = pair[0] - b'0';
            let low = pair.get(1).map_or(0x0f, |digit| digit - b'0');
            out.push((high << 4) | low);
        }
        return out;
    }
    if is_base64(id)
        && let Ok(decoded) = URL_SAFE_NO_PAD.decode(id)
    {
        if decoded.first().is_some_and(|first| *first >= 0xfd) {
            let mut out = vec![0xfd];
            out.extend(decoded);
            return out;
        }
        return decoded;
    }
    let mut out = vec![0xff];
    out.extend_from_slice(id.as_bytes());
    out
}

/// OpenSearch's `Uid.isURLBase64WithoutPadding`: unpadded URL-safe base64 whose unused trailing bits are zero.
fn is_base64(id: &str) -> bool {
    let last = id.chars().last().unwrap_or_default();
    let fits = match id.len() % 4 {
        0 => true,
        2 => "AQgw".contains(last),
        3 => "AEIMQUYcgkosw048".contains(last),
        _ => false,
    };
    fits && id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

#[cfg(test)]
mod tests;

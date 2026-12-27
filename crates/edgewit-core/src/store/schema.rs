//! The fixed tantivy schema of every index (ADR 0006, 0008).

use tantivy::{
    IndexSortByField, Order,
    schema::{
        FAST, Field, IndexRecordOption, JsonObjectOptions, STORED, Schema, TextFieldIndexing,
        TextOptions,
    },
};

use super::{FIELDS, NORMS, SEQ_NO, TEXT, text};
use crate::{kept_order, search::sort::SortField};

/// The key that the documents of an index with `index.sort` are ordered by (ADR 0273).
const ORDER: &str = "_order";

/// How tantivy orders the documents of an index with [`ORDER`].
pub(super) fn by_order() -> IndexSortByField {
    IndexSortByField {
        field: ORDER.to_owned(),
        order: Order::Asc,
    }
}

/// The key's field, when `schema` has one.
pub(crate) fn order_of(schema: &Schema) -> Option<Field> {
    schema.get_field(ORDER).ok()
}

/// What [`fixed`] has, and the key of an index that is ordered by `fields`, if any.
pub(super) fn ordered(fields: &[SortField]) -> Schema {
    let (fixed, _) = fixed();
    if fields.is_empty() {
        return fixed;
    }
    let mut schema = Schema::builder();
    for (_, entry) in fixed.fields() {
        schema.add_field(entry.clone());
    }
    if kept_order::is_number(fields) {
        schema.add_u64_field(ORDER, FAST);
    } else {
        schema.add_bytes_field(ORDER, FAST);
    }
    schema.build()
}

/// The schema and its fields: `_id`, `_source`, `_version`, `_seq_no`, [`FIELDS`], [`TEXT`] and [`NORMS`].
pub(super) fn fixed() -> (Schema, [Field; 7]) {
    let mut schema = Schema::builder();
    // No field norms: `_id` is matched, never scored by length (ADR 0082).
    let id = schema.add_text_field(
        "_id",
        TextOptions::default()
            .set_indexing_options(
                TextFieldIndexing::default()
                    .set_tokenizer("raw")
                    .set_fieldnorms(false)
                    .set_index_option(IndexRecordOption::Basic),
            )
            .set_stored(),
    );
    let source = schema.add_bytes_field("_source", STORED);
    let version = schema.add_u64_field("_version", STORED);
    // A column too, so a read of what was written since a position opens no document (ADR 0171).
    let seq_no = schema.add_u64_field(SEQ_NO, FAST | STORED);
    let options = JsonObjectOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer("raw")
                .set_index_option(IndexRecordOption::Basic),
        )
        .set_fast("raw")
        .set_expand_dots_enabled();
    let fields = schema.add_json_field(FIELDS, options);
    let text = schema.add_json_field(
        TEXT,
        JsonObjectOptions::default()
            .set_indexing_options(
                TextFieldIndexing::default()
                    .set_tokenizer(text::TOKENIZER)
                    .set_index_option(IndexRecordOption::WithFreqsAndPositions),
            )
            .set_expand_dots_enabled(),
    );
    let norms = schema.add_json_field(
        NORMS,
        JsonObjectOptions::default()
            .set_fast("raw")
            .set_expand_dots_enabled(),
    );
    let all = [id, source, version, seq_no, fields, text, norms];
    (schema.build(), all)
}

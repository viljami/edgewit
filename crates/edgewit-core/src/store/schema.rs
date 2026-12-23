//! The fixed tantivy schema of every index (ADR 0006, 0008).

use tantivy::schema::{
    FAST, Field, IndexRecordOption, JsonObjectOptions, STORED, Schema, TextFieldIndexing,
    TextOptions,
};

use super::{FIELDS, NORMS, SEQ_NO, TEXT, text};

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
    // A column too, so a read of what was written since a position opens no document (ADR 0164).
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

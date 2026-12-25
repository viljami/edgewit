use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    analysis::{definitions::Definitions, differences::Differences, registry::Analyzers},
    catalog::IndexMeta,
    document::{self, Rules},
    error::{ErrorKind, IndexError},
    mapping::Mappings,
    term_vectors::ONLY_ASKED,
};

/// Whether an index takes the document `id`, whose fields are split by a `delimited_term_freq` and are as in `fields`.
fn checked(fields: &Value, id: &str, document: &Value) -> Result<(), IndexError> {
    let mut definitions = Definitions::default();
    definitions.set("analyzer.a.tokenizer", &json!("whitespace"));
    definitions.set("analyzer.a.filter", &json!("delimited_term_freq"));
    let analyzers = Analyzers::build(&definitions, Differences::ANY).unwrap();
    let mut properties = fields.clone();
    for field in properties.as_object_mut().unwrap().values_mut() {
        field["analyzer"] = json!("a");
    }
    let mut mappings = Mappings::parse(&json!({"properties": properties})).unwrap();
    mappings.bind(&analyzers).unwrap();
    let mut meta = IndexMeta::new("i").unwrap();
    meta.mappings = mappings;
    document::check(&Rules::of(&meta), id, document.as_object().unwrap())
}

const FREQS: &str = "cannot index positions while using custom TermFrequencyAttribute";

/// A word that counts more than once has no place, so a field that keeps places refuses it.
#[rstest]
#[case::once(json!({"type": "text"}), "a|1 b", None)]
#[case::text(json!({"type": "text"}), "a|2", Some((ErrorKind::IllegalStateException, FREQS)))]
#[case::freqs(json!({"type": "text", "index_options": "freqs"}), "a|2", None)]
#[case::docs(json!({"type": "text", "index_options": "docs"}), "a|200000", None)]
#[case::match_only(json!({"type": "match_only_text"}), "a|2", None)]
#[case::not_indexed(json!({"type": "text", "index": false}), "a|2", None)]
#[case::words(json!({"type": "text", "index_options": "freqs", "term_vector": "yes"}), "a|2", None)]
#[case::vector_places(
    json!({"type": "text", "index_options": "freqs", "term_vector": "with_positions_offsets"}), "a|2",
    Some((
        ErrorKind::IllegalArgumentException,
        "cannot index term vector positions while using custom TermFrequencyAttribute"
    ))
)]
#[case::vector_offsets(
    json!({"type": "text", "index_options": "docs", "term_vector": "with_offsets"}), "a|2",
    Some((
        ErrorKind::IllegalArgumentException,
        "cannot index term vector offsets while using custom TermFrequencyAttribute"
    ))
)]
fn places(#[case] field: Value, #[case] text: &str, #[case] expected: Option<(ErrorKind, &str)>) {
    let refused = checked(&json!({"f": field}), "1", &json!({"f": text})).err();
    let expected = expected.map(|(kind, why)| (kind, format!("field \"f\": {why}")));
    assert_eq!(refused.map(|error| (error.kind, error.reason)), expected);
}

/// The words of all values and fields of a document count together.
#[rstest]
#[case::as_many_as_fit(json!({"f": "a|100000"}), true)]
#[case::one_more(json!({"f": "a|100001"}), false)]
#[case::values(json!({"f": ["a|50000", "a|50000 b"]}), false)]
#[case::fields(json!({"f": "a|50000", "g": "a|50001"}), false)]
#[case::both_fit(json!({"f": "a|50000", "g": "a|50000"}), true)]
fn how_many(#[case] document: Value, #[case] fits: bool) {
    let field = json!({"type": "text", "index_options": "freqs"});
    let fields = json!({"f": field, "g": field});
    let refused = checked(&fields, "1", &document).err();
    assert_eq!(refused.is_none(), fits);
    if let Some(error) = refused {
        assert!(error.reason.starts_with("too many tokens for field"));
    }
}

#[rstest]
#[case::indexed("1", Some("Unable to parse"))]
#[case::only_in_a_request(ONLY_ASKED, None)]
fn a_text_that_no_filter_reads(#[case] id: &str, #[case] expected: Option<&str>) {
    let refused = checked(&json!({"f": {"type": "text"}}), id, &json!({"f": "a|x"})).err();
    assert_eq!(refused.map(|error| error.reason).as_deref(), expected);
}

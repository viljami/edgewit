use rstest::{fixture, rstest};

use super::*;
use crate::mapping::MappingUpdate;

fn parsed(field: &Value) -> Result<Mappings, IndexError> {
    Mappings::parse(&json!({"properties": {"f": field}}))
}

/// Fields that somebody may type in, and others.
#[fixture]
fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "f": {"type": TYPE},
        "o": {"properties": {"f": {"type": TYPE, "max_shingle_size": 2}}},
        "k": {"type": "keyword", "fields": {"s": {"type": TYPE, "max_shingle_size": 4}}},
        "al": {"type": "alias", "path": "f"},
        "t": {"type": "text", "fields": {"_2gram": {"type": "text"}}},
    }}))
    .unwrap()
}

/// The hidden fields are not in the mapping that is shown, and are there again when it is read back.
#[rstest]
#[case::three(json!({"type": TYPE}), 3, &["_2gram", "_3gram", "_index_prefix"])]
#[case::four(json!({"type": TYPE, "max_shingle_size": 4}), 4, &["_2gram", "_3gram", "_4gram", "_index_prefix"])]
#[case::two_beside_another(json!({"type": TYPE, "max_shingle_size": 2, "fields": {"k": {"type": "keyword"}}}), 2, &["_2gram", "_index_prefix", "k"])]
fn hidden_fields_follow_from_the_type(
    #[case] field: Value,
    #[case] size: u8,
    #[case] names: &[&str],
) {
    let mappings = parsed(&field).unwrap();
    let mut shown = field;
    shown["doc_values"] = false.into();
    shown["max_shingle_size"] = size.into();
    assert_eq!(mappings.render()["properties"]["f"], shown);
    let kept = serde_json::to_value(&mappings).unwrap();
    for mappings in [
        parsed(&shown).unwrap(),
        serde_json::from_value(kept).unwrap(),
        mappings,
    ] {
        let Some(FieldType::Text(text)) = fields::lookup(&mappings, "f") else {
            panic!("no text");
        };
        let mut found: Vec<&str> = text.fields.keys().map(String::as_str).collect();
        found.sort_unstable();
        assert_eq!(found, names);
    }
}

#[rstest]
#[case::whole("f", Some((Typed::Whole(3), "f")))]
#[case::runs("f._2gram", Some((Typed::Runs(2), "f")))]
#[case::starts("f._index_prefix", Some((Typed::Starts(3), "f")))]
#[case::alias("al", Some((Typed::Whole(3), "f")))]
#[case::in_an_object("o.f._2gram", Some((Typed::Runs(2), "o.f")))]
#[case::below_a_keyword("k.s._4gram", Some((Typed::Runs(4), "k.s")))]
#[case::more_words_than_it_has("f._4gram", None)]
#[case::text("t", None)]
#[case::its_own_sub_field("t._2gram", None)]
#[case::no_field("x", None)]
fn parts_are_known_by_their_paths(
    mappings: Mappings,
    #[case] path: &str,
    #[case] expected: Option<(Typed, &str)>,
) {
    let parts = mappings.typed_parts(path);
    let found = parts.as_ref().map(|parts| (parts.on, parts.whole()));
    assert_eq!(found, expected);
    let is_starts = matches!(expected, Some((Typed::Starts(_), _)));
    assert_eq!(mappings.is_starts(path), is_starts);
}

#[rstest]
#[case::two(2, "f._2gram", 2)]
#[case::three(3, "f._3gram", 3)]
#[case::more_than_it_has(4, "f._3gram", 3)]
#[case::more_than_a_byte(300, "f._3gram", 3)]
fn a_phrase_is_made_of_the_longest_runs(
    mappings: Mappings,
    #[case] words: usize,
    #[case] path: &str,
    #[case] size: usize,
) {
    let parts = mappings.typed_parts("f").unwrap();
    assert_eq!(parts.runs(words), (path.to_owned(), size));
    assert_eq!(parts.starts(), "f._index_prefix");
}

/// Java counts a character outside the basic plane as two.
#[rstest]
#[case::nothing("", true)]
#[case::longest("abcdefghijklmnopqrst", true)]
#[case::longer("abcdefghijklmnopqrstu", false)]
#[case::ten_pairs("😀😀😀😀😀😀😀😀😀😀", true)]
#[case::eleven_pairs("😀😀😀😀😀😀😀😀😀😀😀", false)]
fn starts_have_a_length(mappings: Mappings, #[case] start: &str, #[case] expected: bool) {
    let parts = mappings.typed_parts("f").unwrap();
    assert_eq!(parts.has_start(start), expected);
}

#[rstest]
#[case::stored(json!({"store": true}), true)]
#[case::not_stored(json!({"index": false}), false)]
#[case::in_the_index(json!({}), true)]
fn a_value_is_indexed_or_stored(#[case] params: Value, #[case] whole_is_kept: bool) {
    let mut field = json!({"type": TYPE, "index": params == json!({})});
    let params = params.as_object().unwrap().clone();
    field.as_object_mut().unwrap().extend(params);
    let mappings = parsed(&field).unwrap();
    let Some(FieldType::Text(text)) = fields::lookup(&mappings, "f") else {
        panic!("no text");
    };
    assert_eq!(keeps_nothing(&mappings, "f", text), !whole_is_kept);
}

#[rstest]
#[case::too_long(json!({"max_shingle_size": 5}), "[max_shingle_size] must be at least [2] and at most [4], got [5]")]
#[case::doc_values(json!({"doc_values": true}), "Cannot set [doc_values] on field of type [search_as_you_type]")]
#[case::of_text(json!({"index_phrases": true}), "unknown parameter [index_phrases] on mapper [f] of type [search_as_you_type]")]
#[case::hidden_name(json!({"fields": {"_2gram": {"type": "text"}}}), "Field [f._2gram] is defined more than once")]
fn other_parameters_are_refused(#[case] params: Value, #[case] reason: &str) {
    let mut field = json!({"type": TYPE});
    let params = params.as_object().unwrap().clone();
    field.as_object_mut().unwrap().extend(params);
    assert_eq!(parsed(&field).unwrap_err().reason, reason);
}

/// The parts take what the field says of its index.
#[rstest]
#[case::given(false)]
#[case::default(true)]
fn parts_are_indexed_as_the_field_is(#[case] norms: bool) {
    let mappings = parsed(&json!({"type": TYPE, "norms": norms, "index": norms})).unwrap();
    for path in ["f", "f._2gram", "f._index_prefix"] {
        assert_eq!(mappings.has_norms(path), norms, "{path}");
        assert_eq!(mappings.is_indexed(path), norms, "{path}");
    }
}

#[rstest]
#[case::same(json!({"type": TYPE}), None)]
#[case::longer(json!({"type": TYPE, "max_shingle_size": 4}), Some("[max_shingle_size] from [3] to [4]"))]
#[case::text(json!({"type": "text"}), Some("cannot be changed from type [search_as_you_type] to [text]"))]
fn runs_keep_their_length(#[case] field: Value, #[case] refused: Option<&str>) {
    let mut mappings = parsed(&json!({"type": TYPE})).unwrap();
    let update = MappingUpdate::parse(&json!({"properties": {"f": field}})).unwrap();
    let merged = mappings
        .merge(&update)
        .map_err(|error| error.reason.replace("parameter ", ""));
    match refused {
        None => assert!(merged.is_ok(), "{merged:?}"),
        Some(part) => {
            let reason = merged.unwrap_err();
            assert!(reason.contains(part), "{reason}");
        }
    }
}

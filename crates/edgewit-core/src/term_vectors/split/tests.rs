use rstest::rstest;
use serde_json::json;

use super::*;
use crate::analysis::{definitions::Definitions, differences::Differences, registry::Analyzers};

/// The places of `words` as `word@position:start-end`, in the order of the words.
fn shown(words: BTreeMap<String, Vec<Place>>) -> Vec<String> {
    words
        .into_iter()
        .flat_map(|(word, places)| {
            places.into_iter().map(move |place| {
                format!("{word}@{}:{}-{}", place.position, place.start, place.end)
            })
        })
        .collect()
}

fn owned(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn mappings() -> Mappings {
    let mut mappings = Mappings::parse(&json!({"properties": {
        "english": {"type": "text", "analyzer": "english"},
        "near": {"type": "text", "position_increment_gap": 2},
        "word": {"type": "keyword", "normalizer": "lowercase"},
    }}))
    .unwrap();
    mappings.bind(&Analyzers::builtin()).unwrap();
    mappings
}

#[rstest]
#[case::one("near", &["a b a"], &["a@0:0-1", "a@2:4-5", "b@1:2-3"])]
#[case::gap("near", &["a", "b  c"], &["a@0:0-1", "b@3:2-3", "c@4:5-6"])]
#[case::a_stop_word_at_the_end("english", &["fox the", "dog"], &["dog@102:8-11", "fox@0:0-3"])]
#[case::a_stop_word_alone("english", &["the", "dog"], &["dog@101:4-7"])]
#[case::whole("word", &["A b", "C"], &["a b@0:0-3", "c@1:4-5"])]
#[case::beyond_ascii("near", &["é 🦊 x", "y"], &["x@2:5-6", "y@5:7-8", "é@0:0-1", "🦊@1:2-4"])]
fn words_stand_where_the_index_has_them(
    #[case] path: &str,
    #[case] values: &[&str],
    #[case] expected: &[&str],
) {
    let mappings = mappings();
    let split = Split::of(&mappings, path, None);

    assert_eq!(shown(split.words(&owned(values))), expected);
}

#[rstest]
#[case::gap("near", &["a", "b  c", "d"], &["a@0:0-1", "b@3:2-3", "c@4:5-6", "d@7:7-8"])]
#[case::a_stop_word_at_the_end("english", &["fox the", "dog"], &["dog@101:8-11", "fox@0:0-3"])]
#[case::a_stop_word_first("english", &["the", "the dog"], &["dog@1:4-7"])]
#[case::a_stop_word_between("english", &["fox", "the", "dog"], &["dog@101:8-11", "fox@0:0-3"])]
#[case::whole("word", &["A b", "C"], &["a b@0:0-3", "c@1:4-5"])]
fn words_split_again_follow_the_last_word(
    #[case] path: &str,
    #[case] values: &[&str],
    #[case] expected: &[&str],
) {
    let mappings = mappings();
    let split = Split::of(&mappings, path, None);

    assert_eq!(shown(split.words_again(&owned(values))), expected);
}

#[rstest]
#[case::named("keyword", &["The Fox@0:0-7"])]
#[case::unknown("nope", &["fox@1:4-7", "the@0:0-3"])]
fn another_analyzer_takes_the_place_of_the_own(#[case] name: &str, #[case] expected: &[&str]) {
    let mappings = mappings();
    let split = Split::of(&mappings, "english", Some(&name.to_owned()));

    assert_eq!(shown(split.words(&owned(&["The Fox"]))), expected);
}

/// The reason is the cause of OpenSearch's error.
#[test]
fn a_text_that_a_filter_refuses() {
    let mut definitions = Definitions::default();
    definitions.set("analyzer.a.tokenizer", &json!("whitespace"));
    definitions.set("analyzer.a.filter", &json!("delimited_payload"));
    let analyzers = Analyzers::build(&definitions, Differences::ANY).unwrap();
    let split = Split::Analyzed(analyzers.analyzer("a").unwrap());

    assert_eq!(split.check(&owned(&["a|1", "b"])), Ok(()));
    let error = split.check(&owned(&["a|1", "b|x"])).unwrap_err();

    assert_eq!(
        (error.kind, error.reason.as_str()),
        (
            ErrorKind::Exception,
            "failed to execute term vector request"
        )
    );
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(cause.reason, "For input string: \"x\"");
}

#[test]
fn a_place_shows_what_is_asked() {
    let mut place = Place {
        position: 1,
        start: 2,
        end: 3,
        times: 1,
        payload: Some([1, 2, 255].into()),
    };
    let shown = |place: &Place, [positions, offsets, payloads]: [bool; 3]| {
        place.shown(Kept {
            positions,
            offsets,
            payloads,
        })
    };

    assert_eq!(shown(&place, [true, false, false]), json!({"position": 1}));
    assert_eq!(
        shown(&place, [false, true, false]),
        json!({"start_offset": 2, "end_offset": 3})
    );
    assert_eq!(
        shown(&place, [false, false, true]),
        json!({"payload": "AQL/"})
    );
    // An empty one is none.
    place.payload = Some([].into());
    assert_eq!(shown(&place, [false, false, true]), json!({}));
}

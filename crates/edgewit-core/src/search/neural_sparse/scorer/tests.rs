//! The sums, over more documents than are summed up at once.

use std::collections::BTreeMap;

use rstest::{fixture, rstest};
use serde_json::{Map, Value, json};

use super::*;
use crate::search::column::tests::segment;

const COUNT: u32 = 3 * WINDOW + 100;

/// What a document weighs by each word. Few have `rare`, many `often`, and all `always`; none of the second window has
/// another.
fn weights(doc: u32) -> Vec<(&'static str, f32)> {
    let is_in_gap = (WINDOW..2 * WINDOW).contains(&doc);
    let mut weights = Vec::new();
    if doc % 501 == 3 && !is_in_gap {
        weights.push(("rare", 4.0));
    }
    if !doc.is_multiple_of(3) && !is_in_gap {
        weights.push(("often", 0.5));
    }
    weights.push(("always", 2.0));
    weights
}

#[fixture]
#[once]
fn reader() -> SegmentReader {
    segment((0..COUNT).map(|doc| {
        let words = weights(doc).into_iter();
        let kept = |weight| features::kept(weight, false, "", "").unwrap();
        let words = words.map(|(word, weight)| (word.to_owned(), json!(kept(weight))));
        json!({"e": words.collect::<Map<_, _>>()}) as Value
    }))
}

fn scorer(reader: &SegmentReader, words: &[(&str, f32)]) -> Box<dyn Scorer> {
    let words = words.iter().map(|(word, weight)| Word {
        text: (*word).to_owned(),
        path: features::path("e", word),
        weight: *weight,
    });
    let query = SparseQuery {
        words: words.collect(),
        field: "e".to_owned(),
    };
    query.scorer(reader, 2.0).unwrap()
}

/// The sum of each document that has one of `words`, in a scorer with a boost of 2.
fn expected(words: &[(&str, f32)]) -> BTreeMap<DocId, f32> {
    let sums = (0..COUNT).filter_map(|doc| {
        let parts = weights(doc).into_iter().filter_map(|(word, weight)| {
            let asked = words.iter().find(|(asked, _)| *asked == word)?;
            Some(2.0 * asked.1 * weight)
        });
        let parts: Vec<f32> = parts.collect();
        (!parts.is_empty()).then(|| (doc, parts.iter().sum()))
    });
    sums.collect()
}

#[rstest]
#[case::few(&[("rare", 1.5)])]
#[case::many(&[("often", 3.0)])]
#[case::all(&[("always", 1.0)])]
#[case::together(&[("rare", 1.5), ("often", 3.0), ("gone", 9.0)])]
#[case::none(&[("gone", 1.0)])]
#[case::no_words(&[])]
fn each_document_gets_the_sum_of_its_words(reader: &SegmentReader, #[case] words: &[(&str, f32)]) {
    let mut scorer = scorer(reader, words);
    let mut found = BTreeMap::new();
    while scorer.doc() != TERMINATED {
        found.insert(scorer.doc(), scorer.score());
        scorer.advance();
    }
    assert_eq!(found, expected(words));
    assert_eq!(scorer.advance(), TERMINATED);
}

#[rstest]
#[case::by_one(1)]
#[case::by_few(70)]
#[case::by_a_window(WINDOW)]
#[case::by_more(2 * WINDOW + 1)]
fn a_search_goes_on_from_any_document(reader: &SegmentReader, #[case] step: u32) {
    let words = [("rare", 1.0), ("often", 1.0)];
    let mut scorer = scorer(reader, &words);
    let expected = expected(&words);
    for target in (0..COUNT + step).step_by(step as usize) {
        let next = expected.range(target..).next();
        let found = scorer.seek(target);
        assert_eq!(found, next.map_or(TERMINATED, |(doc, _)| *doc));
        if let Some((_, score)) = next {
            assert_eq!(scorer.score().to_bits(), score.to_bits());
            assert_eq!(scorer.seek(target), found, "it does not go back");
        }
    }
}

#[rstest]
fn the_size_is_never_more_than_all(reader: &SegmentReader) {
    let count = |words: &[(&str, f32)]| scorer(reader, words).size_hint();
    let rare = u32::try_from(expected(&[("rare", 1.0)]).len()).unwrap();
    assert_eq!(count(&[("rare", 1.0)]), rare);
    assert_eq!(count(&[("rare", 1.0), ("always", 1.0)]), COUNT);
}

#[rstest]
fn an_explanation_names_each_word(reader: &SegmentReader) {
    let words = [("rare", 1.5), ("gone", 1.0), ("often", 3.0)].map(|(word, weight)| Word {
        text: word.to_owned(),
        path: features::path("e", word),
        weight,
    });
    let query = SparseQuery {
        words: words.to_vec(),
        field: "e".to_owned(),
    };
    // Document 1 has only the second word.
    let explained = serde_json::to_value(Weight::explain(&query, reader, 1).unwrap()).unwrap();
    assert_eq!(explained["value"], 1.5);
    let details = explained["details"].as_array().unwrap();
    assert_eq!(details.len(), 1);
    assert_eq!(
        details[0]["description"],
        "Linear function on the e field for the often feature, computed as w * S from:"
    );
    assert_eq!(details[0]["value"], 1.5);
}

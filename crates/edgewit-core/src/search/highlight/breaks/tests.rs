//! What Java's `BreakIterator` answers for random texts (JDK 25, the one OpenSearch 3.10.1 runs on). `java.json` has for
//! each text the break after and before every place, first of sentences and then of words, -1 for none, and at last what
//! one iterator over the sentences answers when it is asked for the breaks before and after each place in order.

use super::{Breaks, Iter};

type Answers = Vec<Option<i64>>;
type Recorded = (
    String,
    Answers,
    Answers,
    Answers,
    Answers,
    Vec<(usize, i64, i64)>,
);

fn recorded() -> Vec<Recorded> {
    serde_json::from_str(include_str!("java.json")).unwrap()
}

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn answer(found: Option<usize>) -> i64 {
    found.map_or(-1, |at| i64::try_from(at).unwrap())
}

#[test]
fn breaks_are_where_java_has_them() {
    let mut wrong = Vec::new();
    for (text, after_sentence, before_sentence, after_word, before_word, _) in recorded() {
        let units = units(&text);
        for (breaks, after, before) in [
            (Breaks::Sentence, after_sentence, before_sentence),
            (Breaks::Word, after_word, before_word),
        ] {
            assert_eq!(after.len(), units.len() + 1);
            for (offset, (after, before)) in after.into_iter().zip(before).enumerate() {
                // There are no answers for the middle of a pair.
                let (Some(after), Some(before)) = (after, before) else {
                    continue;
                };
                let found = (
                    answer(Iter::of(breaks, &units).following(offset)),
                    answer(Iter::of(breaks, &units).preceding(offset)),
                );
                if found != (after, before) {
                    wrong.push((text.clone(), breaks, offset, (after, before), found));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn sentences_found_one_after_the_other_are_those_of_java() {
    let mut wrong = Vec::new();
    for (text, .., in_order) in recorded() {
        let units = units(&text);
        let mut sentences = Iter::of(Breaks::Sentence, &units);
        for (at, before, after) in in_order {
            let found = sentences.preceding(at + 1);
            let found = (answer(found), answer(sentences.following(at)));
            if found != (before, after) {
                wrong.push((text.clone(), at, (before, after), found));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

use rstest::rstest;

use tantivy::{
    Index, IndexWriter, doc,
    schema::{STRING, Schema},
};

use super::{Fuzziness, Rule, edits};

#[rstest]
#[case::auto("AUTO", Fuzziness::Auto(3, 6))]
#[case::auto_lowercase("auto", Fuzziness::Auto(3, 6))]
#[case::auto_bounds("AUTO:2,4", Fuzziness::Auto(2, 4))]
#[case::whole("2", Fuzziness::Edits(2.0))]
#[case::fraction("1.5", Fuzziness::Edits(1.5))]
fn fuzziness_reads_auto_and_numbers(#[case] text: &str, #[case] expected: Fuzziness) {
    assert_eq!(Fuzziness::parse(text), Ok(expected));
}

#[rstest]
#[case::word("bogus", "Invalid fuzziness value: bogus")]
#[case::negative("-1", "Invalid fuzziness value: -1")]
#[case::not_a_number("NaN", "Invalid fuzziness value: NaN")]
#[case::longer_word("AUTOx", "Invalid fuzziness value: AUTOx")]
#[case::one_bound("AUTO:2", "failed to find low and high distance values")]
#[case::empty_bound("AUTO:2,", "failed to find low and high distance values")]
#[case::three_bounds("AUTO:1,2,3", "failed to find low and high distance values")]
#[case::word_as_bound("AUTO:2,x", "failed to parse [AUTO:2,x] as a \"auto:int,int\"")]
#[case::swapped_bounds(
    "AUTO:5,3",
    "fuzziness wrongly configured, must be: lowDistance > 0, highDistance > 0 and lowDistance <= highDistance "
)]
fn fuzziness_refuses_anything_else(#[case] text: &str, #[case] reason: &str) {
    assert_eq!(Fuzziness::parse(text).unwrap_err().reason, reason);
}

#[rstest]
#[case::auto_short(Fuzziness::Auto(3, 6), "fo", 0)]
#[case::auto_medium(Fuzziness::Auto(3, 6), "fox", 1)]
#[case::auto_long(Fuzziness::Auto(3, 6), "foxtrot", 2)]
#[case::truncated(Fuzziness::Edits(1.5), "fox", 1)]
#[case::below_one(Fuzziness::Edits(0.5), "fox", 0)]
#[case::at_most_two(Fuzziness::Edits(3.0), "fox", 2)]
fn the_distance_is_at_most_two_edits(
    #[case] fuzziness: Fuzziness,
    #[case] term: &str,
    #[case] expected: usize,
) {
    assert_eq!(fuzziness.distance(term), expected);
}

fn rule(max_edits: usize, transpositions: bool) -> Rule {
    Rule {
        max_edits,
        prefix_length: 0,
        transpositions,
    }
}

#[rstest]
#[case::same("fox", "fox", rule(1, true), Some(0))]
#[case::substitution("fox", "fax", rule(1, true), Some(1))]
#[case::insertion("foxs", "foxes", rule(1, true), Some(1))]
#[case::transposition("fxo", "fox", rule(1, true), Some(1))]
#[case::transposition_as_two("fxo", "fox", rule(1, false), None)]
#[case::too_far("fox", "cat", rule(2, true), None)]
#[case::two_edits("foxs", "fox", rule(2, true), Some(1))]
fn edits_count_lucene_s_restricted_damerau_levenshtein(
    #[case] a: &str,
    #[case] b: &str,
    #[case] rule: Rule,
    #[case] expected: Option<usize>,
) {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    assert_eq!(edits(&a, &b, rule), expected);
}

/// The terms `expand` finds, with their boosts, in an index of `terms` in two segments.
fn found(terms: &[&str], word: &str, rule: Rule, size: Option<usize>) -> Vec<(String, f32)> {
    let mut schema = Schema::builder();
    let field = schema.add_text_field("f", STRING);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 15_000_000).unwrap();
    for part in terms.chunks(terms.len().div_ceil(2)) {
        for term in part {
            writer.add_document(doc!(field => *term)).unwrap();
        }
        writer.commit().unwrap();
    }
    let searcher = index.reader().unwrap().searcher();
    super::terms::expand(
        &searcher,
        super::terms::From::Terms(field, b""),
        word,
        rule,
        size,
    )
    .unwrap()
    .into_iter()
    .map(|term| (term.text, term.boost))
    .collect()
}

#[rstest]
#[case::both_segments("fox", rule(1, true), None, &["fax", "fox", "foxe"])]
#[case::best_two("fox", rule(1, true), Some(2), &["fax", "fox"])]
#[case::best_one("fox", rule(1, true), Some(1), &["fox"])]
#[case::two_edits("fox", rule(2, true), None, &["fax", "fox", "foxe", "foxes", "fée"])]
#[case::no_edit("fox", rule(0, true), None, &["fox"])]
#[case::prefix("fox", Rule { prefix_length: 2, ..rule(1, true) }, None, &["fox", "foxe"])]
#[case::prefix_longer_than_the_word("fox", Rule { prefix_length: 9, ..rule(1, true) }, None, &["fox", "foxe"])]
fn the_dictionary_gives_the_terms_near_a_word(
    #[case] word: &str,
    #[case] rule: Rule,
    #[case] size: Option<usize>,
    #[case] expected: &[&str],
) {
    let terms = [
        "fox", "foxe", "foxes", "cat", "fax", "fox", "fée", "ox!!", "foxtrot",
    ];
    let found: Vec<String> = found(&terms, word, rule, size)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn a_word_too_long_for_an_automaton_finds_the_same() {
    let long = "a".repeat(200);
    let (near, far) = (format!("{long}b"), format!("{long}bcd"));
    let terms = [near.as_str(), far.as_str(), "a", long.as_str()];
    let found = found(&terms, &long, rule(2, true), None);
    assert_eq!(found, [(long, 1.0), (near, 1.0 - 1.0 / 200.0)]);
}

/// Lucene finds an empty term near a word, but no word near an empty text.
#[rstest]
#[case::empty("", &["", "a", "far away"], &[""])]
#[case::no_empty_term("", &["a", "b"], &[])]
#[case::word("a", &["", "b", "far away"], &["", "b"])]
fn nothing_is_near_an_empty_text(
    #[case] word: &str,
    #[case] terms: &[&str],
    #[case] expected: &[&str],
) {
    let found = found(terms, word, rule(1, true), None);

    let found: Vec<&str> = found.iter().map(|(text, _)| text.as_str()).collect();
    assert_eq!(found, expected);
}

/// Lucene ranks a term shorter than its edits last, below one with a boost of 0, and adds nothing to a score for it.
#[test]
fn a_boost_below_0_weighs_nothing() {
    let near = |size| found(&["c", "cd"], "ab", rule(2, true), Some(size));
    assert_eq!(near(1), [("cd".to_owned(), 0.0)]);
    assert_eq!(near(2), [("c".to_owned(), -1.0), ("cd".to_owned(), 0.0)]);

    let weight = |boost: f32| {
        let text = "c".to_owned();
        super::terms::Expanded { text, boost }.weight().to_bits()
    };
    assert_eq!([weight(-1.0), weight(0.25)], [0.0, 0.25].map(f32::to_bits));
}

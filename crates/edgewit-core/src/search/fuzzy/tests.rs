use rstest::rstest;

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
#[case::word("bogus")]
#[case::half_bounds("AUTO:2")]
fn fuzziness_refuses_anything_else(#[case] text: &str) {
    assert_eq!(
        Fuzziness::parse(text),
        Err(format!("Invalid fuzziness value: {text}"))
    );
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

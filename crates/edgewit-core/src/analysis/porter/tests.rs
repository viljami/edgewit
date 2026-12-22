//! Porter's own examples, each checked with OpenSearch 3.10.1's `porter_stem`. The compatibility test
//! `analyze_languages` compares 29,000 more words.

use rstest::rstest;

use super::stem;

#[rstest]
#[case::step_1a(&[("caresses", "caress"), ("ponies", "poni"), ("cats", "cat")])]
#[case::step_1b(&[("agreed", "agre"), ("feed", "feed"), ("bled", "bled"), ("sized", "size"), ("hopping", "hop"),
    ("falling", "fall"), ("filing", "file")])]
#[case::step_1c(&[("happy", "happi"), ("sky", "sky")])]
#[case::step_2(&[("relational", "relat"), ("rational", "ration"), ("possibly", "possibl"), ("geology", "geologi")])]
#[case::step_3(&[("formative", "form"), ("hopefulness", "hope")])]
#[case::step_4(&[("replacement", "replac"), ("adoption", "adopt"), ("communism", "commun")])]
#[case::step_5(&[("probate", "probat"), ("rate", "rate"), ("cease", "ceas"), ("controll", "control")])]
#[case::short_or_not_english(&[("is", "is"), ("s", "s"), ("", ""), ("2000", "2000"), ("naïve", "naïv")])]
fn stems(#[case] words: &[(&str, &str)]) {
    for (word, expected) in words {
        assert_eq!(stem(word), *expected, "{word}");
    }
}

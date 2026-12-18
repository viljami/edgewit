use rstest::rstest;

use super::lucene;

#[rstest]
#[case::words("quick fox", "quick fox")]
#[case::prefix("logs*", "logs*")]
#[case::and("quick + fox", "quick AND fox")]
#[case::or("quick | fox", "quick OR fox")]
#[case::not("quick -fox", "quick -fox")]
#[case::phrase("\"quick fox\" dog", "\"quick fox\" dog")]
#[case::group("(quick | fox) + dog", "(quick OR fox) AND dog")]
#[case::lucene_specials("a:b c^2 [x]", "a\\:b c\\^2 \\[x\\]")]
#[case::operator_words("cats AND dogs", "cats \\AND dogs")]
#[case::dangling_operators("+ quick | | fox +", "quick OR fox")]
#[case::unclosed_group("(quick fox", "(quick fox)")]
#[case::stray_close("quick) fox", "quick fox")]
#[case::trailing_not("quick -", "quick")]
#[case::inner_star("a*b", "a\\*b")]
fn rewrites_into_lucene_syntax(#[case] simple: &str, #[case] expected: &str) {
    assert_eq!(lucene(simple), expected);
}

use rstest::rstest;

use super::check;

#[rstest]
#[case::plain("My-id_1", None)]
#[case::as_long_as_it_can_be(&"a".repeat(256), None)]
#[case::longer(&"a".repeat(257), Some("is too long, max length is 256"))]
#[case::empty(" ", Some("is invalid"))]
#[case::like_one_of_the_cluster("_a", Some("must not start with '_'"))]
#[case::like_an_option("-a", Some("must not start with '-'"))]
#[case::another_letter(
    "a.b",
    Some(
        "must contain only letters, digits, underscores, and hyphens, and must start with a letter or digit"
    )
)]
fn an_id_has_letters_digits_and_lines(#[case] id: &str, #[case] why: Option<&str>) {
    let refused = check("model", id).err().map(|refusal| refusal.reason);
    assert_eq!(refused, why.map(|why| format!("model id {why}")));
}

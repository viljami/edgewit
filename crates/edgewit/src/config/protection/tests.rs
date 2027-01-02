use rstest::rstest;

use super::*;

#[rstest]
#[case::all_of_it("[A-Z][a-z]+", "Word", true)]
#[case::a_part("[A-Z][a-z]+", "a Word", false)]
#[case::java_reads_it(r"\p{Upper}\w*", "Word", true)]
fn a_password_fits_as_a_whole(#[case] pattern: &str, #[case] password: &str, #[case] fits: bool) {
    let shape = shape(pattern, None).unwrap();

    assert_eq!((shape.fits)(password), fits);
    assert_eq!(shape.message, "Password does not match validation regex");
}

#[test]
fn a_message_is_told_as_it_is_and_an_unreadable_expression_refused() {
    let shaped = shape("a", Some("only a")).unwrap();

    assert_eq!(shaped.message, "only a");
    assert!(shape("(", None).is_err());
}

#[rstest]
#[case::on(true)]
#[case::off(false)]
fn indices_are_protected_when_enabled(#[case] enabled: bool) {
    let set = ProtectedIndices {
        enabled,
        indices: vec!["a".to_owned()],
        roles: Vec::new(),
    };

    let is_shut = format!("{:?}", set.protection()) != format!("{:?}", Protection::default());

    assert_eq!(is_shut, enabled);
}

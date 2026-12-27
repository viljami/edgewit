use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::openai("https://api.openai.com/v1/embeddings", true)]
#[case::bedrock("https://bedrock-runtime.us-east-1.amazonaws.com/model/x/invoke", true)]
#[case::vertex("https://us-central1-aiplatform.googleapis.com/v1/projects/p", true)]
#[case::not_encrypted("http://api.openai.com/v1/embeddings", false)]
#[case::another_host("https://api.openai.com.example/v1", false)]
#[case::another_line("https://api.openai.com/\nhttps://a.example/", false)]
#[case::unknown("https://models.example/v1", false)]
fn known_services_are_trusted_from_the_start(#[case] url: &str, #[case] trusted: bool) {
    let checked = Trusted::default().check(&Store::default(), url);
    assert_eq!(checked.is_ok(), trusted);
    if let Err(refusal) = checked {
        assert_eq!(
            (refusal.status, refusal.reason.as_str()),
            (
                400,
                "Connector URL is not matching the trusted connector endpoint regex"
            )
        );
    }
}

#[test]
fn a_new_setting_is_followed_at_once() {
    let (trusted, settings) = (Trusted::default(), Store::default());
    let (old, new) = ("https://api.openai.com/v1", "http://models.example/v1");
    assert!(trusted.check(&settings, old).is_ok());
    let changed = json!({TRUSTED: ["http://models\\.example/.*"]});
    settings.set_transient(changed.as_object().expect("an object"));
    assert!(trusted.check(&settings, new).is_ok());
    assert!(trusted.check(&settings, old).is_err());
}

#[rstest]
#[case::part_of_a_url(json!(["models"]), "http://models.example/", false)]
#[case::one_of_two(json!(["a", "http://models.*"]), "http://models.example/", true)]
#[case::either_side_of_an_or(json!(["http://a|http://b"]), "http://ab", false)]
#[case::none(json!([]), "", false)]
fn an_expression_fits_all_of_a_url(#[case] value: Value, #[case] url: &str, #[case] trusted: bool) {
    let settings = Store::default();
    let changed = json!({TRUSTED: value});
    settings.set_transient(changed.as_object().expect("an object"));
    assert_eq!(Trusted::default().check(&settings, url).is_ok(), trusted);
}

#[rstest]
#[case::list(json!(["a", "b"]), json!(["a", "b"]))]
#[case::text(json!("a, b"), json!(["a", "b"]))]
#[case::nothing(json!(""), json!([]))]
#[case::number(json!([1]), json!(["1"]))]
#[case::no_list(json!(1), json!(["1"]))]
fn expressions_are_kept_as_a_list(#[case] value: Value, #[case] kept: Value) {
    let checked = check(TRUSTED, &value).expect("it can be used");
    assert_eq!(checked, kept);
}

#[rstest]
#[case::not_closed("(", "unclosed group")]
#[case::too_large("(a{1000}){1000}", "size limit")]
fn an_expression_that_cannot_be_used_is_refused(#[case] written: &str, #[case] why: &str) {
    let reason = check(TRUSTED, &json!([written]))
        .expect_err("refused")
        .body()["error"]["reason"]
        .to_string();
    assert!(reason.contains(TRUSTED), "{reason}");
    assert!(reason.contains(why), "{reason}");
}

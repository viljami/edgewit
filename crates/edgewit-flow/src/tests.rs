use super::*;

#[test]
fn a_refusal_is_only_its_reason() {
    assert_eq!(Refusal::new(404, "no").body(), json!({"error": "no"}));
}

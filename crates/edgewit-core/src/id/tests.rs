use super::*;
use crate::error::ErrorKind;

#[test]
fn generated_ids_are_20_url_safe_characters_and_unique() {
    let ids: Vec<String> = (0..100).map(|_| generate().unwrap()).collect();
    for id in &ids {
        assert_eq!(id.len(), 20, "{id}");
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "{id}"
        );
    }
    let mut unique = ids.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), ids.len());
}

#[test]
fn ids_up_to_512_bytes_are_accepted() {
    check(&"é".repeat(256)).unwrap();
    let error = check(&"x".repeat(513)).unwrap_err();
    assert_eq!(error.kind, ErrorKind::ActionRequestValidationException);
    assert!(
        error
            .reason
            .ends_with("is too long, must be no longer than 512 bytes but was: 513;"),
        "{}",
        error.reason
    );
}

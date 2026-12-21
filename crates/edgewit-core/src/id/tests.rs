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

#[test]
fn document_ids_are_20_url_safe_characters_whose_bytes_sort_in_the_order_they_were_made() {
    let ids: Vec<String> = (0..1000).map(|_| document().unwrap()).collect();
    for id in &ids {
        assert_eq!(id.len(), 20, "{id}");
        assert!(
            id.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
            "{id}"
        );
    }
    let bytes: Vec<Vec<u8>> = ids
        .iter()
        .map(|id| URL_SAFE_NO_PAD.decode(id).unwrap())
        .collect();
    assert!(bytes.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn document_ids_from_one_process_differ_only_in_their_time_and_counter() {
    let decode = |id: String| URL_SAFE_NO_PAD.decode(id).unwrap();
    let first = decode(document().unwrap());
    let second = decode(document().unwrap());
    assert_eq!(first.len(), 15);
    assert_eq!(first[6..11], second[6..11]);
    let counter = |bytes: &[u8]| u32::from_be_bytes(bytes[11..].try_into().unwrap());
    assert!(counter(&second) > counter(&first));
}

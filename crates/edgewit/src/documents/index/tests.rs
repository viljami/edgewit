//! `require_utf8` passes valid text through and refuses an invalid byte with OpenSearch's error.

use edgewit_core::error::{ErrorKind, IndexError};

use super::require_utf8;

#[test]
fn require_utf8_passes_valid_text_through() {
    assert_eq!(require_utf8("café ☕".as_bytes()).unwrap(), "café ☕");
    assert_eq!(require_utf8(br#"{"a":1}"#).unwrap(), r#"{"a":1}"#);
}

#[test]
fn require_utf8_refuses_an_invalid_byte_as_opensearch_does() {
    assert_eq!(
        require_utf8(b"ab\xffcd").unwrap_err(),
        IndexError::mapper_parsing("failed to parse").with_caused_by(IndexError::of(
            ErrorKind::JsonParseException,
            "Invalid UTF-8 start byte 0xff",
        ))
    );
}

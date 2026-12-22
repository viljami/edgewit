use std::collections::BTreeMap;

use axum::http::{HeaderMap, HeaderValue};
use edgewit_security::user::User;

use super::{HEADER, Identity};

fn kirk() -> Identity {
    Identity {
        user: User {
            name: "kirk".to_owned(),
            backend_roles: vec!["captain".to_owned()],
            attributes: BTreeMap::from([("ship".to_owned(), "enterprise".to_owned())]),
            security_roles: Vec::new(),
        },
        roles: ["own_documents".to_owned()].into(),
    }
}

#[test]
fn the_identity_survives_the_header() {
    let mut headers = HeaderMap::new();
    headers.insert(HEADER, kirk().header().expect("a header"));

    assert_eq!(Identity::from_headers(&headers), Some(Some(kirk())));
}

#[test]
fn no_header_is_no_identity() {
    assert_eq!(Identity::from_headers(&HeaderMap::new()), Some(None));
}

#[test]
fn an_unreadable_header_is_an_error_not_an_anonymous_request() {
    let mut headers = HeaderMap::new();
    headers.insert(HEADER, HeaderValue::from_static("not-base64!"));

    assert_eq!(Identity::from_headers(&headers), None);
}

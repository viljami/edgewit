use std::{collections::BTreeMap, sync::Arc};

use axum::http::{Extensions, HeaderMap, HeaderValue};
use edgewit_security::{authn::Subject, privileges::Privileges, user::User};

use rstest::rstest;

use super::{FORWARD_AS, HEADER, Identity, outgoing};
use crate::security::Caller;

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

/// A user without restrictions is sent along only where the other node needs to know who it is.
#[rstest]
#[case::a_search("/_search", true)]
#[case::a_reindex("/_reindex", true)]
#[case::a_point_in_time(crate::search::pit::PATH, true)]
#[case::a_monitor("/_plugins/_alerting/monitors", true)]
#[case::a_document("/i/_doc/1", false)]
fn a_user_is_sent_where_it_is_needed(#[case] path: &str, #[case] sent: bool) {
    let caller = Subject {
        user: kirk().user,
        privileges: Privileges::default(),
    };
    let mut extensions = Extensions::new();
    extensions.insert(Caller(Arc::new(caller)));
    let mut headers = HeaderMap::new();
    let way = outgoing("forward", path, &extensions, &mut headers).ok();
    assert_eq!(way, Some(if sent { FORWARD_AS } else { "forward" }));
    assert_eq!(headers.contains_key(HEADER), sent);
}

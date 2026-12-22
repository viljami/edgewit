use axum::http::Request;

use super::route::ids_of;

#[test]
fn ids_come_from_the_body_first_then_the_path_then_the_query() {
    let parts = |uri: &str| {
        Request::get(uri)
            .body(())
            .expect("a request")
            .into_parts()
            .0
    };
    assert_eq!(
        ids_of(&parts("/_search/scroll/a,b"), br#"{"scroll_id":["c"]}"#),
        ["c"]
    );
    assert_eq!(ids_of(&parts("/_search/scroll/a,b"), b""), ["a", "b"]);
    assert_eq!(ids_of(&parts("/_search/scroll?scroll_id=x"), b""), ["x"]);
    assert!(ids_of(&parts("/_search/scroll"), b"").is_empty());
}

#[test]
fn point_in_time_ids_come_from_the_body_or_the_path() {
    let parts = |uri: &str| {
        Request::delete(uri)
            .body(())
            .expect("a request")
            .into_parts()
            .0
    };
    assert_eq!(
        ids_of(&parts("/_search/point_in_time"), br#"{"pit_id":["p"]}"#),
        ["p"]
    );
    assert_eq!(ids_of(&parts("/_search/point_in_time/_all"), b""), ["_all"]);
}

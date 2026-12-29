use rstest::rstest;

use super::*;

#[rstest]
#[case::a_question(Take::Ask)]
#[case::a_share(Take::First(7))]
#[case::nothing(Take::First(0))]
#[case::too_late(Take::Late)]
fn a_node_is_told_what_to_take(#[case] take: Take) {
    let request = told(Request::new(Body::empty()), Some(&[Take::Ask, take]), 1);

    assert_eq!(Take::of(true, request.headers()), take);
    assert_eq!(Take::of(false, request.headers()), Take::All);
}

#[test]
fn a_node_that_is_told_nothing_takes_up_to_max_docs() {
    let request = told(Request::new(Body::empty()), None, 0);

    let take = Take::of(true, request.headers());

    assert_eq!((take, take.limit(Some(3))), (Take::All, Some(3)));
    assert_eq!(Take::First(2).limit(Some(3)), Some(2));
}

use super::{max_buckets, with_max_buckets};

#[test]
fn a_search_may_have_a_limit_of_its_own() {
    let of_the_node = max_buckets();
    with_max_buckets(Some(3), || {
        assert_eq!(max_buckets(), 3);
        with_max_buckets(None, || assert_eq!(max_buckets(), of_the_node));
        assert_eq!(max_buckets(), 3);
    });
    assert_eq!(max_buckets(), of_the_node);
}

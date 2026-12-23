use super::Compared;

#[test]
fn a_primary_is_compared_once_in_each_term_and_again_after_a_write_it_could_not_finish() {
    let compared = Compared::default();
    assert!(!compared.holds("a", 0, 1));

    compared.keep("a", 0, 1);
    assert!(compared.holds("a", 0, 1));
    assert!(!compared.holds("a", 0, 2), "another term");
    assert!(!compared.holds("a", 1, 1), "another shard");

    compared.forget("a", 0);
    assert!(!compared.holds("a", 0, 1));
}

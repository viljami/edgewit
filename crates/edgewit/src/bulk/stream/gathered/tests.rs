use rstest::rstest;

use super::Gathered;

const INDEX: &str = "{\"index\":{}}\n{\"a\":1}\n";
const DELETE: &str = "{\"delete\":{\"_id\":\"1\"}}\n";

fn gathered(chunks: &[&str]) -> Gathered {
    let mut gathered = Gathered::default();
    for chunk in chunks {
        gathered.chunk(chunk.as_bytes());
    }
    gathered
}

#[rstest]
#[case::nothing(&[], 0, "")]
#[case::whole(&[INDEX], 1, INDEX)]
#[case::without_a_document(&[DELETE, DELETE], 2, "{\"delete\":{\"_id\":\"1\"}}\n{\"delete\":{\"_id\":\"1\"}}\n")]
#[case::an_action_waits_for_its_document(&["{\"index\":{}}\n"], 0, "")]
#[case::a_document_that_looks_like_an_action(&["{\"index\":{}}\n{\"delete\":1}\n"], 1, "{\"index\":{}}\n{\"delete\":1}\n")]
#[case::an_empty_document(&["{\"index\":{}}\n\n"], 1, "{\"index\":{}}\n\n")]
#[case::in_pieces(&["{\"ind", "ex\":{}}", "\n{\"a\":", "1}\n{\"in"], 1, INDEX)]
#[case::empty_lines_between(&["\n \n", INDEX, "\n"], 1, "\n \n{\"index\":{}}\n{\"a\":1}\n")]
#[case::no_action(&["nothing\n"], 1, "nothing\n")]
#[case::an_unknown_action(&["{\"nope\":{}}\n"], 1, "{\"nope\":{}}\n")]
fn whole_operations_are_taken(
    #[case] chunks: &[&str],
    #[case] operations: usize,
    #[case] taken: &str,
) {
    let mut gathered = gathered(chunks);

    assert_eq!(gathered.operations(), operations);
    assert_eq!(gathered.bytes(), taken.len());
    assert_eq!(gathered.take(), taken.as_bytes());
    assert_eq!((gathered.operations(), gathered.bytes()), (0, 0));
}

#[test]
fn an_operation_goes_on_after_the_ones_before_it_are_taken() {
    let mut gathered = gathered(&[INDEX, "{\"index\":{}}\n{\"b\""]);

    assert_eq!(gathered.unfinished(), 17);
    assert_eq!(gathered.take(), INDEX.as_bytes());
    assert_eq!(gathered.unfinished(), 17);
    gathered.chunk(b":2}\n{\"delete\":{}}\n");

    assert_eq!(gathered.operations(), 2);
    assert_eq!(
        gathered.take(),
        "{\"index\":{}}\n{\"b\":2}\n{\"delete\":{}}\n".as_bytes()
    );
}

#[rstest]
#[case::finished(&[], "")]
#[case::empty_lines(&["\n", "  \n"], "")]
#[case::an_action(&["{\"index\":{}}\n"], "{\"index\":{}}\n")]
#[case::half_a_line(&["{\"ind"], "{\"ind")]
fn the_rest_is_what_was_not_finished(#[case] chunks: &[&str], #[case] rest: &str) {
    assert_eq!(gathered(chunks).rest(), rest.as_bytes());
}

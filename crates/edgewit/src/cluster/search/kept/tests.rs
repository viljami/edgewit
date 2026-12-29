use rstest::rstest;

use super::*;

#[rstest]
#[case::silent(None)]
#[case::on(Some(true))]
#[case::off(Some(false))]
fn a_node_reads_what_another_wrote(#[case] kept: Option<bool>) {
    let mut headers = HeaderMap::new();
    write(kept, &mut headers);
    assert_eq!(read(&headers), kept);
    assert_eq!(headers.len(), usize::from(kept.is_some()));
}

use rstest::rstest;

use super::*;

/// The numbers of states and classes are those in Lucene's source code.
#[rstest]
#[case::standard(include_bytes!("standard.bin"), 59, 29)]
#[case::classic(include_bytes!("classic.bin"), 50, 12)]
#[case::uax_url_email(include_bytes!("uax_url_email.bin"), 11_673, 95)]
fn files(#[case] bytes: &[u8], #[case] states: usize, #[case] classes: usize) {
    let tables = Tables::read(bytes).unwrap();
    assert_eq!(tables.actions.len(), states);
    assert_eq!(tables.classes, classes);
    assert_eq!(tables.next.len(), states * classes);
    // Every state that follows is there.
    let last = tables.next.iter().filter(|next| **next != NONE).max();
    assert!(last.is_some_and(|last| usize::from(*last) < states));
    assert!(tables.ranges.is_sorted_by(|(a, _), (b, _)| a < b));
    assert!(
        tables
            .ranges
            .iter()
            .all(|(_, class)| usize::from(*class) < classes)
    );
}

#[test]
fn characters_beyond_the_basic_plane_have_their_class() {
    let tables = Tables::read(include_bytes!("standard.bin")).unwrap();
    // Han, letters and emoji, there and here.
    assert_eq!(tables.class('𠀀'), tables.class('中'));
    assert_eq!(tables.class('𝒳'), tables.class('a'));
    assert_ne!(tables.class('😀'), tables.class('a'));
    assert_ne!(tables.class('a'), tables.class('1'));
}

#[test]
fn a_broken_file_is_none() {
    assert!(Tables::read(b"no zlib").is_none());
}

use rstest::rstest;

use super::*;

/// An entry for `a/b@R` as `ktutil` writes it: its key's version in one byte and, if `long` is not empty, in four.
fn entry(version: u8, kind: u8, length: u8, long: &[u8]) -> Vec<u8> {
    let content = [
        &[0, 2, 0, 1, b'R', 0, 1, b'a', 0, 1, b'b'][..],
        &[0, 0, 0, 1, 1, 2, 3, 4, version, 0, kind, 0, length],
        &vec![7; length.into()],
        long,
    ]
    .concat();
    let size = u32::try_from(content.len()).expect("small").to_be_bytes();
    [&size[..], &content].concat()
}

fn file(entries: &[&[u8]]) -> Vec<u8> {
    [&[5, 2][..], &entries.concat()].concat()
}

#[test]
fn a_keytab_holds_the_keys_of_services() {
    let hole = [&(-3_i32).to_be_bytes()[..], &[1, 2, 3]].concat();
    let keys = read(&file(&[
        &entry(3, 18, 32, &[]),
        &hole,
        &[0; 4],
        &entry(3, 23, 16, &[]),
        &entry(44, 17, 16, &[0, 0, 1, 44]),
        &entry(5, 20, 32, &[0, 0, 0, 0]),
    ]))
    .expect("a keytab");
    let found: Vec<_> = keys
        .iter()
        .map(|entry| (entry.service.to_string(), entry.version, entry.kind))
        .collect();
    let service = "a/b@R".to_owned();
    // RC4 is left out.
    assert_eq!(
        found,
        [
            (service.clone(), 3, 18),
            (service.clone(), 300, 17),
            (service, 5, 20)
        ]
    );
    assert_eq!(keys[0].key, Key::new(18, &[7; 32]));
}

#[rstest]
#[case::nothing(&[])]
#[case::another_file(b"-----BEGIN")]
#[case::old_format(&[5, 1])]
#[case::cut_size(&[5, 2, 0, 0])]
#[case::cut_entry(&[5, 2, 0, 0, 0, 9, 0, 1])]
#[case::cut_name(&[5, 2, 0, 0, 0, 4, 0, 1, 0, 9])]
fn what_is_cut_or_something_else_is_no_keytab(#[case] bytes: &[u8]) {
    assert!(read(bytes).is_none());
}

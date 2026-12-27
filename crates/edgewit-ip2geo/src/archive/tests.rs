use std::io::{ErrorKind, Read as _, Write as _};

use flate2::{Compression, write::DeflateEncoder};
use rstest::rstest;

use super::{DEFLATED, IS_ENCRYPTED, IS_LARGE, LARGE_SIZES, SIZES, SIZES_FOLLOW, STORED, find};

/// How a file of a test is packed.
#[derive(Clone, Copy, Default)]
struct Packed {
    method: u16,
    flags: u16,
    /// Its sizes have eight bytes.
    is_large: bool,
    /// The sizes after it come without their mark.
    is_unmarked: bool,
}

fn packed(content: &[u8], method: u16) -> Vec<u8> {
    if method != DEFLATED {
        return content.to_vec();
    }
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(content).unwrap();
    encoder.finish().unwrap()
}

/// A file as an archive has it.
fn file(name: &str, content: &str, how: Packed) -> Vec<u8> {
    let bytes = packed(content.as_bytes(), how.method);
    let sizes = [bytes.len() as u64, content.len() as u64];
    let follow = how.flags & SIZES_FOLLOW != 0;
    let mut file = b"PK\x03\x04\x14\x00".to_vec();
    file.extend(how.flags.to_le_bytes());
    file.extend(how.method.to_le_bytes());
    file.extend([0; 8]);
    let mut extra = vec![9, 9, 1, 0, 7];
    for size in sizes {
        let size = u32::try_from(size).unwrap();
        let written = if how.is_large { IS_LARGE } else { size };
        file.extend(if follow { 0 } else { written }.to_le_bytes());
    }
    if how.is_large {
        extra.extend(LARGE_SIZES.to_le_bytes());
        extra.extend(16_u16.to_le_bytes());
        extra.extend(sizes[1].to_le_bytes());
        extra.extend(sizes[0].to_le_bytes());
    }
    file.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
    file.extend(u16::try_from(extra.len()).unwrap().to_le_bytes());
    file.extend(name.as_bytes());
    file.extend(extra);
    file.extend(bytes);
    if follow {
        if !how.is_unmarked {
            file.extend(SIZES);
        }
        file.extend([1; 4]);
        for size in sizes {
            let bytes = size.to_le_bytes();
            file.extend(&bytes[..if how.is_large { 8 } else { 4 }]);
        }
    }
    file
}

/// The file `b.csv` of an archive with `a.csv` before it.
fn second(how: Packed) -> std::io::Result<Option<String>> {
    let mut archive = file("a.csv", &"first ".repeat(500), how);
    archive.extend(file("b.csv", "second", how));
    archive.extend(b"PK\x01\x02 and so on");
    read(&archive, "B.CSV")
}

fn read(archive: &[u8], name: &str) -> std::io::Result<Option<String>> {
    let Some(mut content) = find(archive, name)? else {
        return Ok(None);
    };
    let mut text = String::new();
    content.read_to_string(&mut text)?;
    Ok(Some(text))
}

#[rstest]
#[case::stored(Packed::default())]
#[case::deflated(Packed { method: DEFLATED, ..Packed::default() })]
#[case::large_and_stored(Packed { is_large: true, ..Packed::default() })]
#[case::large(Packed { method: DEFLATED, is_large: true, ..Packed::default() })]
#[case::sizes_follow(Packed { method: DEFLATED, flags: SIZES_FOLLOW, ..Packed::default() })]
#[case::large_sizes_follow(Packed { method: DEFLATED, flags: SIZES_FOLLOW, is_large: true, ..Packed::default() })]
#[case::sizes_follow_unmarked(
    Packed { method: DEFLATED, flags: SIZES_FOLLOW, is_unmarked: true, ..Packed::default() }
)]
fn a_file_is_found_behind_others(#[case] how: Packed) {
    assert_eq!(second(how).unwrap().as_deref(), Some("second"));
}

#[rstest]
#[case::encrypted(Packed { flags: IS_ENCRYPTED, method: DEFLATED, ..Packed::default() }, "the archive is encrypted")]
#[case::unknown(Packed { method: 12, ..Packed::default() }, "the archive has files packed with method 12")]
#[case::endless(
    Packed { method: STORED, flags: SIZES_FOLLOW, ..Packed::default() },
    "the archive does not say how long a file is"
)]
fn an_archive_that_cannot_be_read_says_why(#[case] how: Packed, #[case] why: &str) {
    assert_eq!(second(how).unwrap_err().to_string(), why);
}

#[test]
fn a_file_that_is_not_there_is_none() {
    let mut archive = file("a.csv", "first", Packed::default());
    archive.extend(b"PK\x01\x02");
    assert_eq!(read(&archive, "b.csv").unwrap(), None);
    assert_eq!(read(b"not an archive", "b.csv").unwrap(), None);
}

#[test]
fn an_archive_that_ends_too_early_is_an_error() {
    let archive = file("a.csv", "first", Packed::default());
    for cut in [10, archive.len() - 2, archive.len()] {
        let error = read(&archive[..cut], "b.csv").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::UnexpectedEof, "{cut}");
    }
    // The additional fields say that they are longer than they are.
    let mut archive = file("a", "first", Packed::default());
    archive[33] = 200;
    let error = read(&archive, "b.csv").unwrap_err();
    assert_eq!(error.to_string(), "the archive is damaged");
}

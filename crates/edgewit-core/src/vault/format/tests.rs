use std::io::Write as _;

use rstest::rstest;

use super::*;

fn data_key() -> hkdf::Prk {
    hkdf::Prk::new_less_safe(hkdf::HKDF_SHA256, &[7; 32])
}

fn seal(cipher: Cipher, content: &[u8]) -> Vec<u8> {
    let header = Header::new(cipher, Kind::File, 1).unwrap();
    let key = FileKey::derive(&data_key(), &header).unwrap();
    let mut sealer = Sealer::new(Vec::new(), &header, key).unwrap();
    sealer.write_all(content).unwrap();
    sealer.flush().unwrap();
    sealer.finish().map(std::mem::take).unwrap()
}

/// The content of the whole file `sealed`.
fn open(sealed: &[u8]) -> io::Result<Vec<u8>> {
    let header = Header::read(sealed)?.expect("a header");
    let key = FileKey::derive(&data_key(), &header)?;
    let len = content_len(sealed.len() as u64)?;
    open_chunks(&key, &sealed[HEADER..], 0, len)
}

fn text(len: usize) -> Vec<u8> {
    (0..len).map(|at| u8::try_from(at % 251).unwrap()).collect()
}

#[rstest]
fn a_file_opens_as_it_was_sealed(
    #[values(Cipher::Aes256Gcm, Cipher::ChaCha20Poly1305)] cipher: Cipher,
    #[values(0, 1, CHUNK - 1, CHUNK, CHUNK + 1, 2 * CHUNK, 2 * CHUNK + 7)] len: usize,
) {
    let content = text(len);

    let sealed = seal(cipher, &content);

    assert_eq!(open(&sealed).unwrap(), content);
    assert_eq!(content_len(sealed.len() as u64).unwrap(), len as u64);
    let chunks = len.div_ceil(CHUNK).max(1);
    assert_eq!(sealed.len(), HEADER + len + chunks * TAG);
}

#[test]
fn any_changed_byte_is_noticed() {
    let sealed = seal(Cipher::Aes256Gcm, b"some text");
    for at in 0..sealed.len() {
        let mut changed = sealed.clone();
        changed[at] ^= 0x40;
        let opened = Header::read(&changed)
            .ok()
            .flatten()
            .and_then(|_| open(&changed).ok());
        assert_eq!(opened, None, "byte {at}");
    }
}

/// Cut anywhere, at the end of a chunk too, and with chunks in another order.
#[test]
fn a_file_with_parts_missing_or_moved_does_not_open() {
    let sealed = seal(Cipher::Aes256Gcm, &text(2 * CHUNK + 7));
    for len in [
        HEADER,
        HEADER + TAG - 1,
        HEADER + SEALED_CHUNK,
        HEADER + SEALED_CHUNK + TAG,
        HEADER + 2 * SEALED_CHUNK,
        sealed.len() - 1,
    ] {
        open(&sealed[..len]).expect_err(&format!("cut at {len}"));
    }
    // Its size alone tells, where nothing is decrypted.
    for len in [
        0,
        HEADER - 1,
        HEADER + TAG - 1,
        HEADER + SEALED_CHUNK + 1,
        HEADER + SEALED_CHUNK + TAG,
        HEADER + 2 * SEALED_CHUNK + TAG,
    ] {
        content_len(len as u64).expect_err(&format!("size {len}"));
    }
    let mut moved = sealed[..HEADER].to_vec();
    moved.extend_from_slice(&sealed[HEADER + SEALED_CHUNK..HEADER + 2 * SEALED_CHUNK]);
    moved.extend_from_slice(&sealed[HEADER..HEADER + SEALED_CHUNK]);
    moved.extend_from_slice(&sealed[HEADER + 2 * SEALED_CHUNK..]);
    open(&moved).expect_err("chunks in another order");
}

#[test]
fn no_two_files_are_sealed_alike() {
    let (one, other) = (
        seal(Cipher::Aes256Gcm, b"same"),
        seal(Cipher::Aes256Gcm, b"same"),
    );
    assert_ne!(one[SALT..HEADER], other[SALT..HEADER]);
    assert_ne!(one[HEADER..], other[HEADER..]);
}

#[rstest]
#[case::first(0, 1)]
#[case::middle(1, 1)]
#[case::last(2, 1)]
#[case::two(1, 2)]
fn a_part_opens_without_the_rest(#[case] first: usize, #[case] count: usize) {
    let content = text(2 * CHUNK + 7);
    let sealed = seal(Cipher::ChaCha20Poly1305, &content);
    let key = FileKey::derive(&data_key(), &Header::read(&sealed).unwrap().unwrap()).unwrap();
    let end = (HEADER + (first + count) * SEALED_CHUNK).min(sealed.len());

    let part = open_chunks(
        &key,
        &sealed[HEADER + first * SEALED_CHUNK..end],
        first as u64,
        content.len() as u64,
    )
    .unwrap();

    let until = ((first + count) * CHUNK).min(content.len());
    assert_eq!(part, content[first * CHUNK..until]);
}

#[rstest]
fn a_header_reads_as_it_was_written(
    #[values(Cipher::Aes256Gcm, Cipher::ChaCha20Poly1305)] cipher: Cipher,
    #[values(Kind::File, Kind::Log)] kind: Kind,
) {
    let header = Header::new(cipher, kind, 0x0102_0304).unwrap();
    let bytes = header.to_bytes();
    assert_eq!(&bytes[..8], b"EDGEWIT\x01");
    assert_eq!(Header::read(&bytes).unwrap(), Some(header));
}

#[test]
fn a_file_that_starts_otherwise_is_plain() {
    for plain in [&b""[..], b"{}", b"EDGEWI", &[0; 64]] {
        assert_eq!(Header::read(plain).unwrap(), None);
    }
}

#[rstest]
#[case::cut(&b"EDGEWIT\x01\x01"[..], "it ends inside its header")]
#[case::version(&[b"EDGEWIT\x02\x01\x01".as_slice(), &[0; 38]].concat(), "this release does not know its format")]
#[case::cipher(&[b"EDGEWIT\x01\x09\x01".as_slice(), &[0; 38]].concat(), "this release does not know its format")]
#[case::unused_bytes(&[b"EDGEWIT\x01\x01\x01\x01".as_slice(), &[0; 37]].concat(), "this release does not know its format")]
#[case::kind(&[b"EDGEWIT\x01\x01\x09".as_slice(), &[0; 38]].concat(), "this release does not know its format")]
fn a_header_no_one_knows_is_an_error(#[case] bytes: &[u8], #[case] reason: &str) {
    let err = Header::read(bytes).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!("an encrypted file is damaged: {reason}")
    );
}

#[test]
fn ciphers_have_the_names_people_look_up() {
    assert_eq!(Cipher::Aes256Gcm.name(), "AES-256-GCM");
    assert_eq!(Cipher::ChaCha20Poly1305.name(), "ChaCha20-Poly1305");
}

/// `/proc/cpuinfo` lists `aes` on both architectures.
#[test]
fn aes_is_used_where_the_processor_has_it() {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let aes = info.split_whitespace().any(|flag| flag == "aes");
    assert_eq!(Cipher::fastest() == Cipher::Aes256Gcm, aes);
}

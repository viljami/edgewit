//! What an archive must have.

use std::io::{Cursor, Write};

use rstest::rstest;
use tempfile::TempDir;
use zip::{ZipWriter, write::SimpleFileOptions};

use super::*;

fn archive(files: &[(&str, &str)]) -> Cursor<Vec<u8>> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in files {
        archive
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(text.as_bytes()).unwrap();
    }
    archive.finish().unwrap()
}

#[rstest]
#[case::onnx(&[("m.onnx", "model"), ("tokenizer.json", "words")], "model.onnx")]
#[case::torch(&[("m.pt", "model"), ("tokenizer.json", "words")], "model.pt")]
#[case::in_a_directory(&[("a/m.pt", "model"), ("a/tokenizer.json", "words"), ("a/config.json", "")], "model.pt")]
#[case::from_a_mac(
    &[("__MACOSX/._m.pt", "x"), ("m.pt", "model"), ("__MACOSX/tokenizer.json", "x"), ("tokenizer.json", "words")],
    "model.pt"
)]
fn the_two_files_are_written(#[case] files: &[(&str, &str)], #[case] model: &str) {
    let dir = TempDir::new().unwrap();
    for most in [10, 12] {
        assert_eq!(unpack(archive(files), dir.path(), most, true).unwrap(), 10);
    }
    assert_eq!(model_in(dir.path()), dir.path().join(model));
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    assert_eq!(
        (read(model), read(TOKENIZER)),
        ("model".to_owned(), "words".to_owned())
    );
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[rstest]
#[case::no_model(&[("tokenizer.json", "")], "the archive must have one [.pt] or [.onnx] file")]
#[case::two_models(&[("a.pt", ""), ("b.onnx", "")], "the archive must have one [.pt] or [.onnx] file")]
#[case::no_tokenizer(&[("a.pt", "")], "the archive has no [tokenizer.json]")]
#[case::too_large(&[("a.pt", "123456"), ("tokenizer.json", "12345")], "it has more than 10 bytes")]
#[case::model_too_large(&[("a.pt", "12345678901"), ("tokenizer.json", "")], "it has more than 10 bytes")]
fn other_archives_are_refused(#[case] files: &[(&str, &str)], #[case] reason: &str) {
    let dir = TempDir::new().unwrap();
    let refused = unpack(archive(files), dir.path(), 10, true).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!("The model cannot be used: {reason}")
    );
}

#[test]
fn what_is_no_archive_is_refused() {
    let dir = TempDir::new().unwrap();
    let refused = unpack(Cursor::new(b"<html>".to_vec()), dir.path(), 10, true).unwrap_err();
    let start = "The model cannot be used: it is no ZIP archive: ";
    assert!(refused.to_string().starts_with(start), "{refused}");
}

#[test]
fn weights_of_words_need_no_model() {
    let files = [("a/idf.json", "{}"), ("a/tokenizer.json", "words")];
    let dir = TempDir::new().unwrap();
    assert_eq!(unpack(archive(&files), dir.path(), 10, false).unwrap(), 7);
    let read = |name: &str| std::fs::read_to_string(dir.path().join(name)).unwrap();
    assert_eq!(
        (read(WEIGHTS), read(TOKENIZER)),
        ("{}".to_owned(), "words".to_owned())
    );
}

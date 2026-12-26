use rstest::rstest;
use tempfile::TempDir;

use super::*;
use crate::tests::unpacked;

const PLENTY: usize = 1 << 20;

/// The tokenizer of a model, and `weights`.
fn files(weights: Option<&str>) -> TempDir {
    let dir = unpacked("sparse-bert-torch.zip");
    if let Some(weights) = weights {
        std::fs::write(dir.path().join(package::WEIGHTS), weights).unwrap();
    }
    dir
}

/// `text` has each piece once, and none of the marks around it.
#[rstest]
#[case::by_the_table(Some(r###"{"motor": 5.5, "##heat": 0.25, "smoke": 3}"###), false, &[("motor", 5.5), ("over", 1.0), ("##heat", 0.25)])]
#[case::without_one(None, false, &[("motor", 1.0), ("over", 1.0), ("##heat", 1.0)])]
#[case::by_number(Some(r#"{"motor": 5.5}"#), true, &[("6", 5.5), ("20", 1.0), ("21", 1.0)])]
fn each_piece_has_its_weight(
    #[case] weights: Option<&str>,
    #[case] is_by_id: bool,
    #[case] words: &[(&str, f32)],
) {
    let lookup = Lookup::load(files(weights).path(), PLENTY).unwrap();
    let words: Vec<_> = (words.iter())
        .map(|(word, weight)| ((*word).to_owned(), *weight))
        .collect();
    assert_eq!(lookup.words("Motor overheat motor", is_by_id), words);
    assert_eq!(lookup.words("", is_by_id), []);
}

#[test]
fn a_damaged_table_is_refused() {
    let refused = Lookup::load(files(Some("[1]")).path(), PLENTY).unwrap_err();
    let reason = refused.to_string();
    let start = "The model cannot be used: [idf.json] cannot be read: ";
    assert!(reason.starts_with(start), "{reason}");
}

#[test]
fn it_takes_the_memory_of_its_files() {
    let dir = files(Some("{}"));
    let size = |name: &str| std::fs::metadata(dir.path().join(name)).unwrap().len();
    let bytes = Lookup::load(dir.path(), PLENTY).unwrap().bytes;
    assert_eq!(bytes as u64, size(package::TOKENIZER) + 2);
    assert!(Lookup::load(dir.path(), bytes).is_ok());
    let refused = Lookup::load(dir.path(), bytes - 1).unwrap_err();
    assert!(matches!(refused, Error::Memory { .. }));
}

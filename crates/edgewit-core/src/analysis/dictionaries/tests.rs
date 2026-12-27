use std::{
    fs,
    sync::{Arc, LazyLock},
};

use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{Source, load};
use crate::analysis::{files, params::Params};

const LOCALE: &str = "Only alphanumeric characters, hyphens, and underscores are allowed.";
const FOLDER: &str =
    "Only alphanumeric characters, hyphens, underscores, and forward slashes are allowed.";

/// Reads dictionaries from a folder where `large` gives a word that has 100 lines as many stems, and `long` one that is
/// far longer.
pub(crate) fn folder() -> &'static TempDir {
    static FOLDER: LazyLock<TempDir> = LazyLock::new(|| {
        let folder = tempfile::tempdir().unwrap();
        files::read_from(folder.path());
        let write = |name: &str, words: &str| {
            let folder = folder.path().join("hunspell").join(name);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("x.aff"), "").unwrap();
            fs::write(folder.join("x.dic"), words).unwrap();
        };
        let lines: Vec<String> = (0..100).map(|n| format!("a st:s{n:03}\n")).collect();
        write("large", &format!("0\n{}", lines.concat()));
        write("long", &format!("0\na st:{}\n", "b".repeat(3000)));
        // Written once here, not by the tests: they run at once, and one could read a half-written file.
        let patterns = "<h><classes>日</classes><patterns>1日</patterns></h>";
        fs::write(folder.path().join("growth.xml"), patterns).unwrap();
        folder
    });
    &FOLDER
}

fn source(settings: &Value) -> Result<Source, String> {
    let params = Params::new(settings.as_object().unwrap());
    Source::define(&params).map_err(|error| error.reason)
}

/// No name leads out of the folder.
#[rstest]
#[case::plain(json!({"locale": "en_US"}), None)]
#[case::one_letter(json!({"locale": "a"}), None)]
#[case::signs(json!({"locale": "a-_b"}), None)]
#[case::folder(json!({"locale": "a", "ref_path": "a/b-c_d/e"}), None)]
#[case::up(json!({"locale": "../a"}), Some(("locale", "../a", LOCALE)))]
#[case::below(json!({"locale": "a/b"}), Some(("locale", "a/b", LOCALE)))]
#[case::sign_first(json!({"locale": "-a"}), Some(("locale", "-a", LOCALE)))]
#[case::sign_last(json!({"locale": "a-"}), Some(("locale", "a-", LOCALE)))]
#[case::folder_up(json!({"locale": "a", "ref_path": "a/../b"}), Some(("ref_path", "a/../b", FOLDER)))]
#[case::folder_from_the_root(json!({"locale": "a", "ref_path": "/a"}), Some(("ref_path", "/a", FOLDER)))]
fn names(#[case] settings: Value, #[case] refused: Option<(&str, &str, &str)>) {
    let expected =
        refused.map(|(name, value, allowed)| format!("Invalid {name}: [{value}]. {allowed}"));
    assert_eq!(source(&settings).err(), expected);
}

#[test]
fn a_dictionary_is_read_once() {
    let place = folder().path().join("hunspell/once");
    fs::create_dir_all(&place).unwrap();
    fs::write(place.join("x.aff"), "").unwrap();
    let once = source(&json!({"locale": "once"})).unwrap();
    let first = once.read().unwrap();
    fs::remove_dir_all(&place).unwrap();
    assert!(Arc::ptr_eq(&first, &once.read().unwrap()));
}

/// The word list has `Dog`, which `dog` is only without regard to case.
#[rstest]
#[case::none(&[], Ok(false))]
#[case::yaml(&[("settings.yml", "# mine\nignore_case: true # yes\n")], Ok(true))]
#[case::yaml_without(&[("settings.yml", "ignore_case: 'false'\n")], Ok(false))]
#[case::yaml_first(&[("settings.yml", ""), ("settings.json", r#"{"ignore_case": true}"#)], Ok(false))]
#[case::json(&[("settings.json", r#"{"ignore_case": true}"#)], Ok(true))]
#[case::text(&[("settings.json", r#"{"ignore_case": "false"}"#)], Ok(false))]
#[case::another(&[("settings.yml", "ignore_case: 1")], Err(": ignore_case must be true or false, not [1]"))]
#[case::no_json(&[("settings.json", "x")], Err(": settings.json: expected value at line 1 column 1"))]
#[case::two(&[("b.aff", "")], Err(" must have one .aff file, but has 2"))]
fn files_of_a_dictionary(#[case] files: &[(&str, &str)], #[case] expected: Result<bool, &str>) {
    let folder = tempfile::tempdir().unwrap();
    let given = [("a.aff", ""), ("a.dic", "1\nDog\n"), ("b.dic", "1\ncat\n")];
    for (file, text) in given.iter().chain(files) {
        fs::write(folder.path().join(file), text).unwrap();
    }
    let read = load(folder.path()).map(|dictionary| {
        assert_eq!(dictionary.stems("cat", true), ["cat"]);
        !dictionary.stems("dog", true).is_empty()
    });
    let shown = folder.path().display();
    assert_eq!(read, expected.map_err(|reason| format!("{shown}{reason}")));
}

//! The `hunspell` token filter with dictionaries in `path.analysis` (ADR 0267).

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

use axum::http::{Method, StatusCode};
use axum_test::TestServer;
use edgewit_core::{analysis::files, catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

/// The folder of all tests here: a process has one.
static FOLDER: LazyLock<TempDir> = LazyLock::new(|| {
    let folder = tempfile::tempdir().unwrap();
    files::read_from(folder.path());
    folder
});

/// Writes the dictionary `name`, in which words of two lines can have an `s`.
fn dictionary(name: &str) -> PathBuf {
    let folder = FOLDER.path().join(name);
    fs::create_dir_all(&folder).unwrap();
    let affixes = "SFX S Y 1\nSFX S 0 s .\nSFX E Y 1\nSFX E 0 es .\n";
    write_whole(&folder.join("a.aff"), affixes);
    let words = "3\ndog/S\naxe/S\nax/E\nmice st:mouse\n";
    write_whole(&folder.join("a.dic"), words);
    folder
}

/// Writes the file at `path` so that a test beside this one, which reads the same file, never finds a part of it.
fn write_whole(path: &Path, text: &str) {
    let mut file = tempfile::NamedTempFile::new_in(FOLDER.path()).unwrap();
    file.write_all(text.as_bytes()).unwrap();
    file.persist(path).unwrap();
}

fn open(data: &Path) -> TestServer {
    let engine = Engine::new(Arc::new(Catalog::open(data).unwrap()), data, 15 << 20);
    engine.recover().unwrap();
    TestServer::new(edgewit::app(Arc::new(engine)))
}

async fn send(server: &TestServer, request: &str, body: &Value) -> (StatusCode, Value) {
    let (method, path) = request.split_once(' ').unwrap();
    let request = server.method(Method::from_bytes(method.as_bytes()).unwrap(), path);
    let answer = match body {
        Value::Null => request.await,
        body => request.json(body).await,
    };
    (answer.status_code(), answer.json())
}

/// The words of `text` after the filter with `settings`, each with its position.
async fn stems(server: &TestServer, mut settings: Value, text: &str) -> String {
    settings["type"] = json!("hunspell");
    let body = json!({
        "tokenizer": "standard",
        "filter": [{"type": "keyword_marker", "keywords": ["dogs"]}, settings],
        "text": text,
    });
    let (status, answer) = send(server, "GET /_analyze", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let tokens = answer["tokens"].as_array().unwrap().iter();
    let shown = tokens.map(|token| {
        let word = token["token"].as_str().unwrap();
        format!("{word}@{}", token["position"])
    });
    shown.collect::<Vec<_>>().join(" ")
}

/// An index whose texts are in the words of the dictionary `locale`.
fn index(filter: &Value) -> Value {
    json!({"settings": {"analysis": {
        "filter": {"words": filter},
        "analyzer": {"default": {"tokenizer": "standard", "filter": ["words"]}},
    }}})
}

#[rstest]
#[case::stems(json!({"locale": "plain"}), "mouse@0 axe@1 ax@1 dog@2 dogs@3 fox@4")]
#[case::old_names(json!({"language": "plain"}), "mouse@0 axe@1 ax@1 dog@2 dogs@3 fox@4")]
#[case::the_longest(json!({"locale": "plain", "longest_only": true}), "mouse@0 axe@1 dog@2 dogs@3 fox@4")]
#[case::a_folder(json!({"ref_path": "my/own", "locale": "plain"}), "mouse@0 axe@1 ax@1 dog@2 dogs@3 fox@4")]
#[tokio::test]
async fn a_word_has_its_stems_at_one_place(#[case] settings: Value, #[case] expected: &str) {
    dictionary("hunspell/plain");
    dictionary("my/own/hunspell/plain");
    let data = tempfile::tempdir().unwrap();
    let server = open(data.path());
    // A marked word stays, and so does one that the dictionary does not have.
    let found = stems(&server, settings, "mice axes dog dogs fox").await;
    assert_eq!(found, expected);
}

#[rstest]
#[case::yaml("settings.yml", "# mine\nignore_case: true # yes\n", "dog@0")]
#[case::yaml_without("settings.yml", "ignore_case: 'false'\n", "Dog@0")]
#[case::json("settings.json", r#"{"ignore_case": true}"#, "dog@0")]
#[case::none("settings.txt", "ignore_case: true\n", "Dog@0")]
#[tokio::test]
async fn capitals_count_unless_the_dictionary_says_so(
    #[case] file: &str,
    #[case] settings: &str,
    #[case] expected: &str,
) {
    let name = format!(
        "case{}",
        expected.len() + file.len() * 10 + settings.len() * 1000
    );
    let folder = dictionary(&format!("hunspell/{name}"));
    // No other case of these letters is in the word list.
    fs::write(folder.join("a.dic"), "1\nDog/S\n").unwrap();
    fs::write(folder.join(file), settings).unwrap();
    let data = tempfile::tempdir().unwrap();
    let found = stems(&open(data.path()), json!({"locale": name}), "DOGS").await;
    assert_eq!(found, expected);
}

/// What is wrong is in the cause, which OpenSearch only writes to its log.
#[rstest]
#[case::missing(&[], ": No such file or directory (os error 2)")]
#[case::no_affixes(&[("a.dic", "0\n")], " must have one .aff file, but has 0")]
#[case::two(&[("a.aff", ""), ("b.aff", "")], " must have one .aff file, but has 2")]
#[case::affixes(&[("a.aff", "FLAG x\n")], ": Unknown flag type: x")]
#[case::settings(&[("a.aff", ""), ("settings.yml", "ignore_case: 1")], ": ignore_case must be true or false, not [1]")]
#[tokio::test]
async fn a_dictionary_that_cannot_be_read(#[case] files: &[(&str, &str)], #[case] reason: &str) {
    let name = format!("bad{}{}", reason.len(), files.len());
    let folder = FOLDER.path().join("hunspell").join(&name);
    if !files.is_empty() {
        fs::create_dir_all(&folder).unwrap();
    }
    for (file, text) in files {
        fs::write(folder.join(file), text).unwrap();
    }
    let data = tempfile::tempdir().unwrap();
    let server = open(data.path());
    let body = index(&json!({"type": "hunspell", "locale": name}));
    let (status, answer) = send(&server, "PUT /i", &body).await;
    let error = json!({
        "type": "illegal_state_exception",
        "reason": format!("Failed to load hunspell dictionary for locale: {name}"),
    });
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        answer["error"],
        json!({
            "root_cause": [error],
            "type": error["type"],
            "reason": error["reason"],
            "caused_by": {"type": "exception", "reason": format!("{}{reason}", folder.display())},
        })
    );
}

/// Nothing is indexed or searched without the stems, other indices work, and the documents are there when the dictionary
/// is back.
#[rstest]
#[tokio::test]
async fn an_index_without_its_dictionary_waits_for_it() {
    let folder = dictionary("hunspell/moved");
    let away = FOLDER.path().join("away");
    let data = tempfile::tempdir().unwrap();
    let find = json!({"query": {"match": {"t": "dog"}}});
    {
        let server = open(data.path());
        let body = index(&json!({"type": "hunspell", "locale": "moved"}));
        for (request, body) in [
            ("PUT /words", &body),
            ("PUT /words/_doc/1?refresh=true", &json!({"t": "two dogs"})),
            ("PUT /other/_doc/1?refresh=true", &json!({"t": "a dog"})),
            ("POST /words/_flush", &Value::Null),
        ] {
            let (status, answer) = send(&server, request, body).await;
            assert!(status.is_success(), "{answer}");
        }
    }
    // As after a start: this process has read the dictionary, so the index names one that it has not.
    let catalog = data.path().join("catalog.json");
    let renamed = fs::read_to_string(&catalog).unwrap();
    assert!(renamed.contains("moved"));
    fs::write(&catalog, renamed.replace("moved", "gone")).unwrap();
    fs::rename(&folder, &away).unwrap();
    {
        let server = open(data.path());
        for (request, body) in [
            ("GET /words/_search", &find),
            ("PUT /words/_doc/2", &json!({"t": "dogs"})),
            ("GET /words/_analyze", &json!({"text": "dogs"})),
        ] {
            let (status, answer) = send(&server, request, body).await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{request}");
            let reason = "Failed to load hunspell dictionary for locale: gone";
            assert_eq!(answer["error"]["caused_by"]["reason"], reason);
        }
        let (_, found) = send(&server, "GET /other/_search", &find).await;
        assert_eq!(found["hits"]["total"]["value"], 1);
    }
    fs::rename(&away, FOLDER.path().join("hunspell/gone")).unwrap();
    let (_, found) = send(&open(data.path()), "GET /words/_search", &find).await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
}

/// An updateable filter is for searches only, as in OpenSearch.
#[rstest]
#[tokio::test]
async fn an_updateable_filter_is_for_searches() {
    dictionary("hunspell/updateable");
    let data = tempfile::tempdir().unwrap();
    let filter = json!({"type": "hunspell", "locale": "updateable", "updateable": true});
    let (status, answer) = send(&open(data.path()), "PUT /i", &index(&filter)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        answer["error"]["reason"],
        "analyzer [default] contains filters [words] that are not allowed to run in all mode."
    );
}

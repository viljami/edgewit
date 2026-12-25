//! Lists of words and rules in files below `path.analysis` (ADR 0268). The expected tokens are those of OpenSearch 3.10.1
//! with the same files.

use std::{
    fs,
    path::Path,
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

fn open(data: &Path) -> TestServer {
    LazyLock::force(&FOLDER);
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

/// The tokens of an `_analyze` request, each with its position.
async fn tokens(server: &TestServer, request: &str, body: &Value) -> String {
    let (status, answer) = send(server, request, body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let tokens = answer["tokens"].as_array().unwrap().iter();
    let shown = tokens.map(|token| {
        let word = token["token"].as_str().unwrap();
        format!("{word}@{}", token["position"])
    });
    shown.collect::<Vec<_>>().join(" ")
}

#[rstest]
#[case::stop_words(json!({"type": "stop"}), "stopwords_path", "# mine\n the \n\n_french_\nThe", "the The cat les # mine", "cat@2 #@4 mine@5")]
#[case::lines_of_other_systems(json!({"type": "stop"}), "stopwords_path", "the\r\ncat\rdog\n\r\n", "the cat dog a", "a@3")]
#[case::a_blank_line_and_a_space_that_joins(json!({"type": "stop"}), "stopwords_path", "\u{3000}\nthe\u{a0}\n\u{a0}\n", "the the\u{a0} \u{3000} a", "the@0 a@2")]
#[case::no_name_of_no_words(json!({"type": "stop"}), "stopwords_path", "_none_\n", "the _none_ a", "the@0 a@2")]
#[case::nothing(json!({"type": "stop"}), "stopwords_path", "", "the a", "the@0 a@1")]
#[case::commas_are_letters(json!({"type": "keep"}), "keep_words_path", "the, cat\ndog", "the, cat dog", "dog@2")]
#[case::keep_whatever_the_case(json!({"type": "keep", "keep_words_case": true}), "keep_words_path", "Dog", "the, cat dog", "dog@2")]
#[case::keywords(json!({"type": "keyword_marker"}), "keywords_path", "dogs\n", "dogs cats", "dogs@0 cat@1")]
#[case::articles(json!({"type": "elision"}), "articles_path", "l\nqu", "l'avion qu'il d'or", "avion@0 il@1 d'or@2")]
#[case::common_words(json!({"type": "common_grams"}), "common_words_path", "_english_\nis", "the cat is", "the@0 the_cat@0 cat@1 cat_is@1 is@2")]
#[case::stems(json!({"type": "stemmer_override"}), "rules_path", "# irregular\nran, running => run", "ran running runs", "run@0 run@1 runs@2")]
#[case::parts_of_words(json!({"type": "dictionary_decompounder"}), "word_list_path", "foot\nball\n", "football Football", "football@0 foot@0 ball@0 Football@1 ball@1")]
#[case::kinds_of_letters(json!({"type": "word_delimiter"}), "type_table_path", "# => ALPHA\n# $ => DIGIT\n", "a#b a$b", "a#b@0 a@1 b@2")]
#[case::words_to_leave(json!({"type": "word_delimiter_graph"}), "protected_words_path", "a-b", "a-b c-d", "a-b@0 c@1 d@2")]
#[case::synonyms(json!({"type": "synonym"}), "synonyms_path", "# rules\r\ntv, television\r\nlaptop => notebook", "tv laptop #", "tv@0 television@0 notebook@1 #@2")]
#[case::synonyms_of_wordnet(json!({"type": "synonym_graph", "format": "wordnet"}), "synonyms_path", "s(100000001,1,'fast',a,1,0).\ns(100000001,2,'quick',a,1,0).", "a quick fox", "a@0 fast@1 quick@1 fox@2")]
#[case::mappings(json!({"type": "mapping"}), "mappings_path", "# mine\nph => f\n\\u0041 => b\n# => x", "phase A #", "fase@0 b@1 x@2")]
#[case::the_list_before_the_file(json!({"type": "stop", "stopwords": ["cat"]}), "stopwords_path", "the", "the cat", "the@0")]
#[case::articles_of_the_list(json!({"type": "elision", "articles": ["l"]}), "articles_path", "qu", "l'avion qu'il", "avion@0 qu'il@1")]
#[case::the_file_before_the_list(json!({"type": "keyword_marker", "keywords": ["cats"]}), "keywords_path", "dogs", "dogs cats", "dogs@0 cat@1")]
#[case::synonyms_of_the_file(json!({"type": "synonym", "synonyms": ["cat, dog"]}), "synonyms_path", " tv, television ", "tv cat", "tv@0 television@0 cat@1")]
#[tokio::test]
async fn a_list_in_a_file(
    #[case] mut component: Value,
    #[case] setting: &str,
    #[case] file: &str,
    #[case] text: &str,
    #[case] expected: &str,
) {
    let data = tempfile::tempdir_in(FOLDER.path()).unwrap();
    fs::write(data.path().join("words.txt"), file).unwrap();
    let folder = data.path().file_name().unwrap().to_str().unwrap();
    component[setting] = json!(format!("{folder}/words.txt"));
    let mut body = json!({"tokenizer": "whitespace", "text": text});
    if component["type"] == "mapping" {
        body["char_filter"] = json!([component]);
    } else {
        // It shows which words are marked.
        let stems = (component["type"] == "keyword_marker").then(|| json!("porter_stem"));
        body["filter"] = std::iter::once(component).chain(stems).collect();
    }
    let server = open(&data.path().join("data"));
    assert_eq!(tokens(&server, "GET /_analyze", &body).await, expected);
}

/// An analyzer with a list has it from a file too.
#[tokio::test]
async fn an_analyzer_with_a_file() {
    fs::write(FOLDER.path().join("stop.txt"), "_english_\nfox\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let server = open(data.path());
    for kind in ["standard", "english", "finnish", "stop"] {
        let analyzer = json!({"type": kind, "stopwords_path": "stop.txt"});
        let body = json!({"settings": {"analysis": {"analyzer": {"a": analyzer}}}});
        let (status, answer) = send(&server, &format!("PUT /{kind}"), &body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let body = json!({"analyzer": "a", "text": "the fox a cat"});
        let found = tokens(&server, &format!("GET /{kind}/_analyze"), &body).await;
        assert_eq!(found, "cat@3", "{kind}");
    }
}

#[rstest]
#[case::missing(
    "stopwords_path",
    "nope.txt",
    "IOException while reading stopwords_path: file not readable",
    Some("No such file or directory (os error 2)")
)]
#[case::synonyms(
    "synonyms_path",
    "nope.txt",
    "IOException while reading synonyms_path_path: file not readable",
    Some("No such file or directory (os error 2)")
)]
#[case::outside(
    "stopwords_path",
    "../a.txt",
    "Resource path must be inside config directory: ../a.txt",
    None
)]
#[case::not_utf_8(
    "stopwords_path",
    "latin.txt",
    "Unsupported character encoding detected while reading stopwords_path: files must be UTF-8 encoded",
    None
)]
#[case::synonyms_not_in_utf_8("synonyms_path", "latin.txt", "Failed to build synonyms", None)]
#[tokio::test]
async fn a_file_that_cannot_be_read(
    #[case] setting: &str,
    #[case] file: &str,
    #[case] reason: &str,
    #[case] cause: Option<&str>,
) {
    fs::write(FOLDER.path().join("latin.txt"), b"caf\xe9\n").unwrap();
    let kind = if setting == "stopwords_path" {
        "stop"
    } else {
        "synonym"
    };
    let data = tempfile::tempdir().unwrap();
    let body =
        json!({"tokenizer": "standard", "filter": [{"type": kind, setting: file}], "text": "a"});
    let (status, answer) = send(&open(data.path()), "GET /_analyze", &body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(answer["error"]["reason"], reason);
    let path = FOLDER.path().join(file);
    let cause = cause.map(
        |cause| json!({"type": "exception", "reason": format!("{}: {cause}", path.display())}),
    );
    assert_eq!(answer["error"].get("caused_by"), cause.as_ref());
}

/// A changed file counts when the index is closed and opened, as in OpenSearch, and not before: a change of the settings
/// leaves the words as they were.
#[tokio::test]
async fn a_changed_file_counts_when_the_index_is_opened() {
    let file = FOLDER.path().join("changed.txt");
    fs::write(&file, "the\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let server = open(data.path());
    let body = json!({"settings": {"analysis": {"analyzer": {
        "default": {"type": "standard", "stopwords_path": "changed.txt"},
    }}}});
    let (status, answer) = send(&server, "PUT /i", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let text = json!({"text": "the cat"});
    fs::write(&file, "cat\n").unwrap();
    for (request, body, expected) in [
        (
            "PUT /i/_settings",
            json!({"index.max_ngram_diff": 3}),
            "cat@1",
        ),
        ("POST /i/_open", Value::Null, "cat@1"),
        ("POST /i/_close", Value::Null, ""),
        ("POST /i/_open", Value::Null, "the@0"),
    ] {
        let (status, answer) = send(&server, request, &body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        if !expected.is_empty() {
            let found = tokens(&server, "GET /i/_analyze", &text).await;
            assert_eq!(found, expected, "after {request}");
        }
    }
}

/// Nothing is indexed or searched without the words, until they are back and the index is opened again.
#[tokio::test]
async fn an_index_without_its_file_waits_for_it() {
    let file = FOLDER.path().join("moved.txt");
    fs::write(&file, "the\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let find = json!({"query": {"match": {"t": "the cat"}}});
    let body = json!({"settings": {"analysis": {"analyzer": {
        "default": {"type": "standard", "stopwords_path": "moved.txt"},
    }}}});
    let server = open(data.path());
    for (request, body) in [
        ("PUT /words", &body),
        ("PUT /words/_doc/1?refresh=true", &json!({"t": "the cat"})),
    ] {
        let (status, answer) = send(&server, request, body).await;
        assert!(status.is_success(), "{answer}");
    }
    fs::remove_file(&file).unwrap();
    for request in ["POST /words/_close", "POST /words/_open"] {
        let (status, answer) = send(&server, request, &Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    for (request, body) in [
        ("GET /words/_search", &find),
        ("PUT /words/_doc/2", &json!({"t": "the dog"})),
        ("GET /words/_analyze", &json!({"text": "the"})),
    ] {
        let (status, answer) = send(&server, request, body).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{request}");
        assert_eq!(
            answer["error"]["caused_by"]["reason"],
            "IOException while reading stopwords_path: file not readable"
        );
    }
    fs::write(&file, "the\n").unwrap();
    for request in ["POST /words/_close", "POST /words/_open"] {
        let (status, answer) = send(&server, request, &Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    let (_, found) = send(&server, "GET /words/_search", &find).await;
    assert_eq!(found["hits"]["total"]["value"], 1, "{found}");
}

/// A synonyms file that grew has the limit that the rules of a new index have.
#[tokio::test]
async fn a_synonyms_file_that_grew_too_long() {
    let file = FOLDER.path().join("grown.txt");
    fs::write(&file, "tv, television\n").unwrap();
    let data = tempfile::tempdir().unwrap();
    let server = open(data.path());
    let body = json!({"settings": {"analysis": {
        "filter": {"f": {"type": "synonym", "synonyms_path": "grown.txt"}},
        "analyzer": {"default": {"tokenizer": "standard", "filter": ["f"]}},
    }}});
    let (status, answer) = send(&server, "PUT /i", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let words: Vec<String> = (0..1001).map(|at| format!("w{at}")).collect();
    fs::write(&file, words.join(",")).unwrap();
    for request in ["POST /i/_close", "POST /i/_open"] {
        let (status, answer) = send(&server, request, &Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    let (status, answer) = send(&server, "GET /i/_analyze", &json!({"text": "tv"})).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let cause = &answer["error"]["caused_by"];
    assert_eq!(cause["reason"], "Failed to build analyzers: [default]");
}

//! The language analyzers word by word, as OpenSearch 3.10.1 answers them, and searches on fields that use them.
//! <https://docs.opensearch.org/3.10/analyzers/language-analyzers/index/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Lines of the word list sent as one text: OpenSearch answers at most 10,000 tokens a request.
const LINES: usize = 200;

/// The tokens `analyzer` makes of `text`: token, offsets and position.
async fn tokens(analyzer: &str, text: &str) -> Vec<(String, usize, usize, usize)> {
    let body = json!({"analyzer": analyzer, "text": text}).to_string();
    let answer = ok("POST", "/_analyze", Some(&body)).await;
    let number = |token: &Value, key: &str| usize::try_from(token[key].as_u64().unwrap()).unwrap();
    answer["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|token| {
            (
                token["token"].as_str().unwrap().to_owned(),
                number(token, "start_offset"),
                number(token, "end_offset"),
                number(token, "position"),
            )
        })
        .collect()
}

/// Every word of a list becomes the stem in the file beside it, at its own offsets and position.
#[rstest]
#[case::finnish(
    "finnish",
    include_str!("words/finnish.txt"),
    include_str!("words/finnish.stems.txt")
)]
#[case::english(
    "english",
    include_str!("words/english.txt"),
    include_str!("words/english.stems.txt")
)]
#[case::danish(
    "danish",
    include_str!("words/danish.txt"),
    include_str!("words/danish.stems.txt")
)]
#[case::dutch(
    "dutch",
    include_str!("words/dutch.txt"),
    include_str!("words/dutch.stems.txt")
)]
#[case::hungarian(
    "hungarian",
    include_str!("words/hungarian.txt"),
    include_str!("words/hungarian.stems.txt")
)]
#[case::irish(
    "irish",
    include_str!("words/irish.txt"),
    include_str!("words/irish.stems.txt")
)]
#[case::norwegian(
    "norwegian",
    include_str!("words/norwegian.txt"),
    include_str!("words/norwegian.stems.txt")
)]
#[case::romanian(
    "romanian",
    include_str!("words/romanian.txt"),
    include_str!("words/romanian.stems.txt")
)]
#[case::russian(
    "russian",
    include_str!("words/russian.txt"),
    include_str!("words/russian.stems.txt")
)]
#[case::turkish(
    "turkish",
    include_str!("words/turkish.txt"),
    include_str!("words/turkish.stems.txt")
)]
#[case::armenian(
    "armenian",
    include_str!("words/armenian.txt"),
    include_str!("words/armenian.stems.txt")
)]
#[case::basque(
    "basque",
    include_str!("words/basque.txt"),
    include_str!("words/basque.stems.txt")
)]
#[case::catalan(
    "catalan",
    include_str!("words/catalan.txt"),
    include_str!("words/catalan.stems.txt")
)]
#[case::estonian(
    "estonian",
    include_str!("words/estonian.txt"),
    include_str!("words/estonian.stems.txt")
)]
#[case::lithuanian(
    "lithuanian",
    include_str!("words/lithuanian.txt"),
    include_str!("words/lithuanian.stems.txt")
)]
#[case::french(
    "french",
    include_str!("words/french.txt"),
    include_str!("words/french.stems.txt")
)]
#[case::german(
    "german",
    include_str!("words/german.txt"),
    include_str!("words/german.stems.txt")
)]
#[case::italian(
    "italian",
    include_str!("words/italian.txt"),
    include_str!("words/italian.stems.txt")
)]
#[case::portuguese(
    "portuguese",
    include_str!("words/portuguese.txt"),
    include_str!("words/portuguese.stems.txt")
)]
#[case::spanish(
    "spanish",
    include_str!("words/spanish.txt"),
    include_str!("words/spanish.stems.txt")
)]
#[case::swedish(
    "swedish",
    include_str!("words/swedish.txt"),
    include_str!("words/swedish.stems.txt")
)]
#[case::arabic(
    "arabic",
    include_str!("words/arabic.txt"),
    include_str!("words/arabic.stems.txt")
)]
#[case::bengali(
    "bengali",
    include_str!("words/bengali.txt"),
    include_str!("words/bengali.stems.txt")
)]
#[case::bulgarian(
    "bulgarian",
    include_str!("words/bulgarian.txt"),
    include_str!("words/bulgarian.stems.txt")
)]
#[case::czech(
    "czech",
    include_str!("words/czech.txt"),
    include_str!("words/czech.stems.txt")
)]
#[case::hindi(
    "hindi",
    include_str!("words/hindi.txt"),
    include_str!("words/hindi.stems.txt")
)]
#[case::indonesian(
    "indonesian",
    include_str!("words/indonesian.txt"),
    include_str!("words/indonesian.stems.txt")
)]
#[case::latvian(
    "latvian",
    include_str!("words/latvian.txt"),
    include_str!("words/latvian.stems.txt")
)]
#[case::persian(
    "persian",
    include_str!("words/persian.txt"),
    include_str!("words/persian.stems.txt")
)]
#[case::sorani(
    "sorani",
    include_str!("words/sorani.txt"),
    include_str!("words/sorani.stems.txt")
)]
#[case::brazilian(
    "brazilian",
    include_str!("words/brazilian.txt"),
    include_str!("words/brazilian.stems.txt")
)]
#[case::galician(
    "galician",
    include_str!("words/galician.txt"),
    include_str!("words/galician.stems.txt")
)]
#[case::greek(
    "greek",
    include_str!("words/greek.txt"),
    include_str!("words/greek.stems.txt")
)]
#[tokio::test]
async fn every_word_has_opensearchs_token(
    #[case] analyzer: &str,
    #[case] words: &str,
    #[case] stems: &str,
) {
    let (words, stems): (Vec<&str>, Vec<&str>) = (words.lines().collect(), stems.lines().collect());
    assert_eq!(words.len(), stems.len());
    let mut compared = 0;
    for (words, stems) in words.chunks(LINES).zip(stems.chunks(LINES)) {
        let text = words.join(" ");
        let stems = stems.join(" ");
        assert_eq!(text.split(' ').count(), stems.split(' ').count());
        let mut expected = Vec::new();
        let mut start = 0;
        for (position, (word, stem)) in text.split(' ').zip(stems.split(' ')).enumerate() {
            let end = start + word.encode_utf16().count();
            if stem != "-" {
                expected.push((stem.to_owned(), start, end, position));
            }
            start = end + 1;
            compared += 1;
        }
        let found = tokens(analyzer, &text).await;
        let wrong: Vec<_> = found
            .iter()
            .zip(&expected)
            .filter(|(a, b)| a != b)
            .collect();
        assert!(wrong.is_empty(), "{wrong:?}");
        assert_eq!(found.len(), expected.len());
    }
    assert!(compared >= 6_000, "{compared}");
}

#[tokio::test]
async fn the_english_possessive_and_several_filters_apply() {
    let english = tokens("english", "The dogs' O’Neil’s ’s").await;
    let body = json!({"tokenizer": "standard", "filter": ["lowercase", "stop"], "text": "The Fox"});
    let filtered = ok("POST", "/_analyze", Some(&body.to_string())).await;

    assert_eq!(
        english,
        [
            ("dog".to_owned(), 4, 8, 1),
            ("o’neil".to_owned(), 10, 18, 2),
            ("s".to_owned(), 20, 21, 3)
        ]
    );
    assert_eq!(
        filtered["tokens"],
        json!([{"token": "fox", "start_offset": 4, "end_offset": 7, "type": "<ALPHANUM>", "position": 1}])
    );
}

#[tokio::test]
async fn explain_shows_the_keyword_attribute_of_a_stemming_analyzer() {
    let body = json!({"analyzer": "finnish", "text": "Taloissamme ja", "explain": true});
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;

    assert_eq!(
        answer["detail"],
        json!({"custom_analyzer": false, "analyzer": {"name": "finnish", "tokens": [{
            "token": "talo", "start_offset": 0, "end_offset": 11, "type": "<ALPHANUM>", "position": 0,
            "bytes": "[74 61 6c 6f]", "keyword": false, "positionLength": 1, "termFrequency": 1,
        }]}})
    );
}

/// Irish writes a prefix before a word, with a hyphen, an apostrophe or a capital; the prefix is not part of the token.
#[tokio::test]
async fn irish_prefixes_leave_their_word() {
    let found = tokens("irish", "t-athair nAthair d'Éireann N-ard").await;

    assert_eq!(
        found,
        [
            ("athair".to_owned(), 2, 8, 1),
            ("athair".to_owned(), 9, 16, 2),
            ("éireann".to_owned(), 17, 26, 3),
            ("ard".to_owned(), 29, 32, 5)
        ]
    );
}

/// Persian and Sorani write a zero width non-joiner inside a word: in Persian it ends the token, in Sorani it is dropped.
#[rstest]
#[case::persian("persian", "کتاب\u{200C}ها ۱۲۳", &[("كتاب", 0, 4, 0), ("123", 8, 11, 2)])]
#[case::sorani("sorani", "کتێبه\u{200C}کان ٣", &[("کتێب", 0, 9, 0), ("3", 10, 11, 1)])]
#[case::hindi("hindi", "हिन्\u{200D}दी १२", &[("हिंद", 0, 7, 0), ("12", 8, 10, 1)])]
#[tokio::test]
async fn joiners_and_digits_of_other_scripts(
    #[case] analyzer: &str,
    #[case] text: &str,
    #[case] expected: &[(&str, usize, usize, usize)],
) {
    let expected: Vec<_> = expected
        .iter()
        .map(|&(token, start, end, position)| (token.to_owned(), start, end, position))
        .collect();
    assert_eq!(tokens(analyzer, text).await, expected);
}

/// Lucene marks the few Dutch words whose stem it takes from a list.
#[tokio::test]
async fn explain_marks_the_dutch_words_with_a_given_stem() {
    let body = json!({"analyzer": "dutch", "text": "Kind eieren", "explain": true, "attributes": ["keyword"]});
    let answer = ok("POST", "/_analyze", Some(&body.to_string())).await;

    assert_eq!(
        answer["detail"]["analyzer"]["tokens"],
        json!([
            {"token": "kinder", "start_offset": 0, "end_offset": 4, "type": "<ALPHANUM>", "position": 0, "keyword": true},
            {"token": "eier", "start_offset": 5, "end_offset": 11, "type": "<ALPHANUM>", "position": 1, "keyword": false},
        ])
    );
}

/// `query_string` brings a pattern to the letters of the field's tokens; `wildcard` and `prefix` take it as it is.
#[rstest]
#[case::turkish_i(json!({"query_string": {"query": "t:IRM*"}}), 1)]
#[case::turkish_regex(json!({"query_string": {"query": "t:/IRM.*/"}}), 1)]
#[case::turkish_fuzzy(json!({"query_string": {"query": "t:IRMA~1"}}), 1)]
#[case::turkish_dotted_i(json!({"query_string": {"query": "t:irm*"}}), 0)]
#[case::romanian_cedilla(json!({"query_string": {"query": "r:şco*"}}), 1)]
#[case::irish_article(json!({"query_string": {"query": "g:d'Ath*"}}), 1)]
#[case::irish_article_inside(json!({"query_string": {"query": "g:a*d'Air"}}), 1)]
#[case::german_umlaut(json!({"query_string": {"query": "d:Häu*"}}), 1)]
#[case::hindi_spelling(json!({"query_string": {"query": "h:हिन्द*"}}), 1)]
#[case::persian_digits(json!({"query_string": {"query": "p:۱۲*"}}), 1)]
#[case::catalan_article(json!({"query_string": {"query": "c:L'Aig*"}}), 1)]
#[case::wildcard(json!({"wildcard": {"t": "IRM*"}}), 0)]
#[case::prefix(json!({"prefix": {"r": "şco"}}), 0)]
#[tokio::test]
async fn patterns_are_in_the_letters_of_the_language(#[case] query: Value, #[case] found: u64) {
    let index = unique_name("languages");
    let mappings = json!({"mappings": {"properties": {
        "c": {"type": "text", "analyzer": "catalan"},
        "d": {"type": "text", "analyzer": "german"},
        "h": {"type": "text", "analyzer": "hindi"},
        "p": {"type": "text", "analyzer": "persian"},
        "t": {"type": "text", "analyzer": "turkish"},
        "g": {"type": "text", "analyzer": "irish"},
        "r": {"type": "text", "analyzer": "romanian"},
    }}});
    put_index(&index, Some(&mappings)).await;
    let document =
        json!({"c": "Aigua", "h": "हिंदि", "p": "123", "d": "Haeuser", "t": "Irmak", "g": "nAthair", "r": "Şcoala"})
            .to_string();
    let path = format!("/{index}/_doc/1?refresh=true");
    assert_eq!(call("PUT", &path, Some(&document)).await.0, 201);
    let body = json!({ "query": query }).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;

    assert_eq!(answer["hits"]["total"]["value"], found);
}

const ENGLISH: &str = "The runner's dogs were Running to the skies";
const FINNISH: &str = "Suurissa taloissamme asuu koiria ja kissoja";

/// What each query finds in one document, and what `highlight` marks. `e` is `english`, `f` is `finnish`, and `s` is
/// `standard` searched with `english`.
#[rstest]
#[case::other_forms(json!({"match": {"e": "runs dog"}}),
    json!({"e": ["The runner's <em>dogs</em> were <em>Running</em> to the skies"]}))]
#[case::phrase(json!({"match_phrase": {"e": "dog were running"}}),
    json!({"e": ["The runner's <em>dogs</em> <em>were</em> <em>Running</em> to the skies"]}))]
#[case::term_is_the_stem(json!({"term": {"e": "run"}}),
    json!({"e": ["The runner's dogs were <em>Running</em> to the skies"]}))]
#[case::prefix_of_a_stem(json!({"prefix": {"e": "run"}}),
    json!({"e": ["The <em>runner's</em> dogs were <em>Running</em> to the skies"]}))]
#[case::wildcard(json!({"wildcard": {"e": "sk*"}}),
    json!({"e": ["The runner's dogs were Running to the <em>skies</em>"]}))]
#[case::query_string(json!({"query_string": {"query": "e:runs AND e:sk*"}}),
    json!({"e": ["The runner's dogs were <em>Running</em> to the <em>skies</em>"]}))]
#[case::finnish(json!({"match": {"f": "talo"}}),
    json!({"f": ["Suurissa <em>taloissamme</em> asuu koiria ja kissoja"]}))]
#[case::search_analyzer(json!({"match": {"s": "running"}}), json!({"s": ["<em>run</em> running"]}))]
#[case::several_fields(json!({"multi_match": {"query": "talon running", "fields": ["e", "f"]}}),
    json!({"e": ["The runner's dogs were <em>Running</em> to the skies"],
        "f": ["Suurissa <em>taloissamme</em> asuu koiria ja kissoja"]}))]
#[case::word_that_is_no_stem(json!({"term": {"e": "running"}}), Value::Null)]
#[case::prefix_longer_than_the_stem(json!({"prefix": {"e": "runni"}}), Value::Null)]
#[case::stop_word(json!({"match": {"e": "the"}}), Value::Null)]
#[case::other_analyzer(json!({"match": {"e": {"query": "running", "analyzer": "standard"}}}), Value::Null)]
#[tokio::test]
async fn searches_find_and_mark_the_other_forms_of_a_word(
    #[case] query: Value,
    #[case] marked: Value,
) {
    let index = unique_name("languages");
    let mappings = json!({"mappings": {"properties": {
        "e": {"type": "text", "analyzer": "english"},
        "f": {"type": "text", "analyzer": "finnish"},
        "s": {"type": "text", "analyzer": "standard", "search_analyzer": "english"},
    }}});
    put_index(&index, Some(&mappings)).await;
    let document = json!({"e": ENGLISH, "f": FINNISH, "s": "run running"}).to_string();
    let path = format!("/{index}/_doc/1?refresh=true");
    assert_eq!(call("PUT", &path, Some(&document)).await.0, 201);
    let body = json!({"query": query, "highlight": {"fields": {"*": {}}}}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;

    assert_eq!(answer["hits"]["hits"][0]["highlight"], marked);
    let found = u64::from(!marked.is_null());
    assert_eq!(answer["hits"]["total"]["value"], found);
}

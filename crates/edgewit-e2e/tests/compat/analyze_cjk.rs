//! Chinese, Japanese and Korean text with the `cjk` analyzer, as OpenSearch 3.10.1 answers.
//! <https://docs.opensearch.org/3.10/analyzers/language-analyzers/cjk/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// `[token, start_offset, end_offset, type, position]` of each token.
#[rstest]
#[case::pairs("cjk", "東京都に", json!([
    ["東京", 0, 2, "<DOUBLE>", 0], ["京都", 1, 3, "<DOUBLE>", 1], ["都に", 2, 4, "<DOUBLE>", 2]]))]
#[case::alone_and_stop_word("cjk", "日 the 本", json!([
    ["日", 0, 1, "<SINGLE>", 0], ["本", 6, 7, "<SINGLE>", 2]]))]
#[case::half_and_full_width("cjk", "ｶﾅ ＡＢＣ", json!([
    ["カナ", 0, 2, "<DOUBLE>", 0], ["abc", 3, 6, "<ALPHANUM>", 1]]))]
#[case::joined_sound_mark("cjk", "ﾃﾞｰﾀ", json!([
    ["デー", 0, 4, "<DOUBLE>", 0], ["ータ", 0, 4, "<DOUBLE>", 1]]))]
#[case::korean_and_latin("cjk", "한국어 k간", json!([
    ["한국", 0, 2, "<DOUBLE>", 0], ["국어", 1, 3, "<DOUBLE>", 1], ["k간", 4, 6, "<ALPHANUM>", 2]]))]
#[case::outside_the_basic_plane("cjk", "𠀀𠮟", json!([["𠀀𠮟", 0, 4, "<DOUBLE>", 0]]))]
#[case::type_of_a_mixed_word("standard", "k간 간_ カ_ 갛.갛 カタ", json!([
    ["k간", 0, 2, "<ALPHANUM>", 0], ["간_", 3, 5, "<ALPHANUM>", 1], ["カ_", 6, 8, "<ALPHANUM>", 2],
    ["갛.갛", 9, 12, "<ALPHANUM>", 3], ["カタ", 13, 15, "<KATAKANA>", 4]]))]
#[tokio::test]
async fn tokens(#[case] analyzer: &str, #[case] text: &str, #[case] expected: Value) {
    let body = json!({"analyzer": analyzer, "text": text}).to_string();
    let answer = ok("POST", "/_analyze", Some(&body)).await;
    let found: Value = answer["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|token| {
            json!([
                token["token"],
                token["start_offset"],
                token["end_offset"],
                token["type"],
                token["position"]
            ])
        })
        .collect();
    assert_eq!(found, expected);
}

const TOKYO: &str = "東京都の天気 Ｅｄｇｅ";
const KYOTO: &str = "京都 天気";

/// The documents each query finds, the best first, with what `highlight` marks. `g` is `greek`.
#[rstest]
#[case::any_pair(json!({"match": {"c": "東京都"}}),
    json!([{"c": ["<em>東京都</em>の天気 Ｅｄｇｅ"]}, {"c": ["<em>京都</em> 天気"]}]))]
#[case::every_pair(json!({"match": {"c": {"query": "東京都", "operator": "and"}}}),
    json!([{"c": ["<em>東京都</em>の天気 Ｅｄｇｅ"]}]))]
#[case::phrase(json!({"match_phrase": {"c": "京都の天気"}}),
    json!([{"c": ["東<em>京都の天気</em> Ｅｄｇｅ"]}]))]
#[case::misspelled(json!({"match": {"c": {"query": "東京と", "fuzziness": 1}}}),
    json!([{"c": ["<em>東京都</em>の天気 Ｅｄｇｅ"]}, {"c": ["<em>京都</em> 天気"]}]))]
#[case::one_letter(json!({"match": {"c": "京"}}), json!([]))]
#[case::last_word_is_a_start(json!({"match_bool_prefix": {"c": "東京都"}}),
    json!([{"c": ["<em>東京都</em>の天気 Ｅｄｇｅ"]}, {"c": ["<em>京都</em> 天気"]}]))]
#[case::pattern_in_full_width(json!({"query_string": {"query": "c:Ｅｄ*"}}),
    json!([{"c": ["東京都の天気 <em>Ｅｄｇｅ</em>"]}]))]
#[case::greek_pattern(json!({"query_string": {"query": "g:ΆΝΘ*"}}),
    json!([{"g": ["Οι <em>άνθρωποι</em>"]}]))]
#[tokio::test]
async fn searches(#[case] query: Value, #[case] marked: Value) {
    let index = unique_name("cjk");
    let mappings = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "c": {"type": "text", "analyzer": "cjk"},
        "g": {"type": "text", "analyzer": "greek"},
    }}});
    put_index(&index, Some(&mappings)).await;
    for (id, document) in [json!({"c": TOKYO, "g": "Οι άνθρωποι"}), json!({"c": KYOTO})]
        .iter()
        .enumerate()
    {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        assert_eq!(call("PUT", &path, Some(&document.to_string())).await.0, 201);
    }
    let body = json!({"query": query, "highlight": {"fields": {"*": {}}}}).to_string();
    let answer = ok("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;

    let found: Value = answer["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| hit["highlight"].clone())
        .collect();
    assert_eq!(found, marked);
}

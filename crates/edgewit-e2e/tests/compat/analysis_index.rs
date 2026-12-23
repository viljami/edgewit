//! Indexes that define their own analyzers in `index.analysis`, as OpenSearch 3.10.1 answers them: the settings, `_analyze`
//! on the index, documents and queries, templates and closed indexes.
//! <https://docs.opensearch.org/3.10/analyzers/custom-analyzer/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{analyzed::places, call::ok, index::unique_name, transcript::Transcript};

/// Analyzers of every kind: from components of the index, from built-in ones, and a built-in analyzer with settings.
fn analysis() -> Value {
    json!({
        "char_filter": {
            "smileys": {"type": "mapping", "mappings": [":)=>happy", ":(=>sad"]},
            "no_hyphens": {"type": "pattern_replace", "pattern": "-", "replacement": ""},
        },
        "tokenizer": {"commas": {"type": "pattern", "pattern": ",\\s*"}},
        "filter": {
            "few_words": {"type": "stop", "stopwords": ["the", "a"]},
            "finnish": {"type": "stemmer", "language": "finnish"},
            "start": {"type": "truncate", "length": 3},
        },
        "analyzer": {
            "default": {"type": "standard", "stopwords": "_english_"},
            "page": {
                "type": "custom", "tokenizer": "standard", "char_filter": ["html_strip", "smileys"],
                "filter": ["lowercase", "few_words", "porter_stem"],
            },
            "tags": {"type": "custom", "tokenizer": "commas", "filter": "lowercase, trim", "position_increment_gap": 0},
            "stems": {"tokenizer": "letter", "filter": ["lowercase", "finnish"]},
            "starts": {"tokenizer": "standard", "filter": ["lowercase", "start"]},
            "code": {"tokenizer": "whitespace", "char_filter": "no_hyphens", "filter": ["uppercase"]},
            "short": {"type": "english", "stem_exclusion": ["running"], "stopwords": "_none_"},
        },
    })
}

fn body() -> Value {
    json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0, "analysis": analysis()},
        "mappings": {"properties": {
            "page": {"type": "text", "analyzer": "page"},
            "tags": {"type": "text", "analyzer": "tags"},
            "suomi": {"type": "text", "analyzer": "stems"},
            "start": {"type": "text", "analyzer": "starts", "search_analyzer": "standard"},
            "code": {"type": "text", "analyzer": "code"},
            "plain": {"type": "text"},
            "short": {"type": "text", "analyzer": "short"},
        }},
    })
}

async fn with_documents(prefix: &str) -> Transcript {
    let mut t = Transcript::create(prefix, &body()).await;
    let documents = [
        json!({"page": "<p>The <b>Running</b> foxes are :)</p>", "tags": ["Red Fox, Dog", "Cat"], "suomi": "Taloissamme",
               "start": "Internationalization", "code": "ab-12 cd-34", "plain": "The fox", "short": "the running foxes"}),
        json!({"page": "a fox runs :(", "tags": "dog,cat", "suomi": "talot ja autot", "start": "Interval training",
               "code": "AB12", "plain": "a fox and the dog", "short": "it runs"}),
        json!({"page": "<script>fox</script>Nothing", "tags": ["cat", "red fox"], "suomi": "auto", "start": "inn",
               "code": "cd34", "plain": "nothing", "short": "running"}),
    ];
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{{index}}/_doc/{id}?refresh=true");
        t.setup("PUT", &path, &document.to_string()).await;
    }
    t
}

#[tokio::test]
async fn settings_show_the_definitions_as_strings() {
    let mut t = Transcript::create("analysis-settings", &body()).await;
    let nested = t.send("GET", "/{index}/_settings", None).await;
    let flat = t
        .send("GET", "/{index}/_settings?flat_settings=true", None)
        .await;
    let one = "/{index}/_settings/index.analysis.filter.start.*";
    let one = t.send("GET", one, None).await;
    let mapping = t.send("GET", "/{index}/_mapping", None).await;
    t.finish().await;

    let flat: serde_json::Map<String, Value> = flat["{index}"]["settings"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(key, _)| key.starts_with("index.analysis."))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut shown = analysis();
    shown["filter"]["start"]["length"] = json!("3");
    shown["analyzer"]["tags"]["position_increment_gap"] = json!("0");
    assert_eq!(nested["{index}"]["settings"]["index"]["analysis"], shown);
    assert_eq!(
        one["{index}"]["settings"]["index"],
        json!({"analysis": {"filter": {"start": {"type": "truncate", "length": "3"}}}})
    );
    assert_json_snapshot!(json!({"settings": flat, "mapping": mapping}));
}

#[tokio::test]
async fn analyze_uses_what_the_index_defines() {
    let mut t = Transcript::create("analysis-analyze", &body()).await;
    let bodies = [
        json!({"analyzer": "page", "text": ["<b>The</b> foxes :)", "a dog"]}),
        json!({"analyzer": "tags", "text": ["Red Fox, Dog", "Cat"]}),
        json!({"analyzer": "short", "text": "the running foxes"}),
        json!({"analyzer": "english", "text": "the running foxes"}),
        json!({"field": "code", "text": "ab-12"}),
        json!({"field": "start", "text": "Interval training"}),
        json!({"text": "The fox"}),
        json!({"analyzer": "default", "text": "The fox"}),
        json!({"tokenizer": "commas", "filter": ["start", "uppercase"], "char_filter": ["no_hyphens"], "text": "a-bcd, efgh"}),
        json!({"tokenizer": "standard", "filter": [{"type": "length", "min": 3}, "finnish"], "text": "ja taloissa"}),
        json!({"analyzer": "page", "explain": true, "text": "The <b>foxes</b>"}),
        json!({"analyzer": "short", "explain": true, "text": "foxes"}),
        json!({"analyzer": "nope", "text": "x"}),
        json!({"tokenizer": "nope", "text": "x"}),
        json!({"tokenizer": "commas", "filter": ["nope"], "text": "x"}),
        json!({"tokenizer": "commas", "char_filter": ["nope"], "text": "x"}),
    ];
    for body in bodies {
        t.send("POST", "/{index}/_analyze", Some(&body.to_string()))
            .await;
    }

    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn queries_find_the_words_that_the_analyzers_make() {
    let mut t = with_documents("analysis-search").await;
    let queries = [
        json!({"match": {"page": "happy FOX"}}),
        json!({"match": {"page": {"query": "happy fox", "operator": "and"}}}),
        json!({"match": {"page": "script"}}),
        json!({"match_phrase": {"page": "foxes run"}}),
        json!({"match_phrase": {"page": {"query": "the running foxes", "analyzer": "page"}}}),
        json!({"match": {"page": {"query": "running", "analyzer": "whitespace"}}}),
        json!({"match_phrase": {"tags": "dog,cat"}}),
        json!({"match": {"suomi": "talossa"}}),
        json!({"match": {"start": "international"}}),
        json!({"match": {"start": "int"}}),
        json!({"match": {"code": "a-b12"}}),
        json!({"match": {"plain": "the"}}),
        json!({"match": {"plain": {"query": "the fox", "operator": "and"}}}),
        json!({"match_phrase": {"short": "running foxes"}}),
        json!({"term": {"page": "fox"}}),
        json!({"match_phrase_prefix": {"page": "running fo"}}),
        json!({"match_bool_prefix": {"code": "ab-12 cd"}}),
        json!({"match_bool_prefix": {"code": "ab-12 cd "}}),
        json!({"query_string": {"query": "page:Happ* OR code:cd-3*"}}),
        json!({"query_string": {"query": "tags:\"red fox\" AND suomi:autoissa"}}),
        json!({"query_string": {"query": "international", "fields": ["start"], "analyzer": "starts"}}),
        json!({"simple_query_string": {"query": "foxes -sad", "fields": ["page"], "default_operator": "and"}}),
        json!({"multi_match": {"query": "running", "fields": ["page", "short"]}}),
        json!({"match": {"page": {"query": "x", "analyzer": "nope"}}}),
    ];
    for query in queries {
        let body =
            json!({"query": query, "_source": false, "sort": ["_doc"], "track_scores": true});
        t.send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
    }

    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

#[tokio::test]
async fn highlights_mark_the_text_that_was_sent() {
    let mut t = with_documents("analysis-highlight").await;
    let queries = [
        json!({"match": {"page": "happy running"}}),
        json!({"match": {"tags": "red fox"}}),
        json!({"match": {"code": "AB12"}}),
        json!({"match": {"start": "int"}}),
        json!({"match_phrase": {"short": "running foxes"}}),
    ];
    let mut marked = Vec::new();
    for query in queries {
        let body = json!({"query": query, "sort": ["_doc"], "highlight": {"fields": {"*": {"number_of_fragments": 0}}}});
        let answer = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        let hits = answer["hits"]["hits"].as_array().unwrap();
        let hits: Vec<Value> = hits
            .iter()
            .map(|hit| json!({"_id": hit["_id"], "highlight": hit["highlight"]}))
            .collect();
        marked.push(json!({"query": query, "hits": hits}));
    }
    t.finish().await;

    assert_json_snapshot!(marked);
}

/// `default_search` goes before the `analyzer` of a field, and after its `search_analyzer`.
#[tokio::test]
async fn default_search_analyzes_queries() {
    let mut create = body();
    create["settings"]["analysis"]["analyzer"]["default_search"] =
        json!({"tokenizer": "standard", "filter": ["lowercase"]});
    create["mappings"]["properties"]["same"] =
        json!({"type": "text", "analyzer": "page", "search_analyzer": "page"});
    let mut t = Transcript::create("analysis-default-search", &create).await;
    for field in ["plain", "page", "start", "same"] {
        let query = json!({"query": {"match": {field: "the FOXES"}}});
        let path = "/{index}/_validate/query?explain=true";
        t.send("POST", path, Some(&query.to_string())).await;
    }
    t.send("GET", "/{index}/_mapping", None).await;

    assert_json_snapshot!(t.finish().await);
}

#[tokio::test]
async fn definitions_change_only_on_a_closed_index() {
    let mut t = Transcript::create("analysis-closed", &body()).await;
    let change = json!({"analysis": {"filter": {"few_words": {"stopwords": ["fox"]}}}}).to_string();
    let more = json!({"analysis": {"analyzer": {"loud": {"tokenizer": "standard", "filter": ["uppercase"]}}}});
    let broken = json!({"analysis": {"analyzer": {"loud": {"tokenizer": "nope"}}}});
    let field = json!({"properties": {"loud": {"type": "text", "analyzer": "loud"}}}).to_string();
    let text = json!({"analyzer": "page", "text": "the fox"}).to_string();
    let open = t.send("PUT", "/{index}/_settings", Some(&change)).await;
    t.send("PUT", "/{index}/_mapping", Some(&field)).await;
    t.setup("POST", "/{index}/_close", "").await;
    t.send("PUT", "/{index}/_settings", Some(&change)).await;
    t.send("PUT", "/{index}/_settings", Some(&more.to_string()))
        .await;
    t.send("PUT", "/{index}/_settings", Some(&broken.to_string()))
        .await;
    t.setup("POST", "/{index}/_open?wait_for_active_shards=1", "")
        .await;
    t.send("POST", "/{index}/_analyze", Some(&text)).await;
    t.send("PUT", "/{index}/_mapping", Some(&field)).await;

    let steps = t.finish().await;
    let reason = open["error"]["reason"].as_str().unwrap();
    let refused = "Can't update non dynamic settings [[index.analysis.filter.few_words.stopwords]] for open indices [[{index}/";
    assert!(reason.starts_with(refused), "{reason}");
    assert_json_snapshot!(steps.as_array().unwrap()[1..]);
}

#[tokio::test]
async fn a_template_brings_its_analyzers() {
    let name = unique_name("analysis-template");
    let template = json!({
        "index_patterns": [format!("{name}-*")],
        "priority": 900,
        "template": {
            "settings": {"number_of_replicas": 0, "analysis": {"analyzer": {"loud": {"tokenizer": "standard", "filter": ["uppercase"]}}}},
            "mappings": {"properties": {"t": {"type": "text", "analyzer": "loud"}}},
        },
    });
    let template_path = format!("/_index_template/{name}");
    ok("PUT", &template_path, Some(&template.to_string())).await;
    let index = format!("/{name}-1");
    ok("PUT", &index, None).await;

    let words = places(
        &format!("{index}/_analyze"),
        &json!({"field": "t", "text": "a fox"}),
    )
    .await;

    ok("DELETE", &index, None).await;
    ok("DELETE", &template_path, None).await;
    assert_eq!(words, ["A 0-1 @0", "FOX 2-5 @1"]);
}

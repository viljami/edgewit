//! What `intervals` finds and refuses: `tests/found.json` has queries made by hand and at random, with the
//! scores and the text that OpenSearch 3.10.1 gave for each, and `tests/refused.json` what it refuses. More are
//! in the compat tests (`intervals.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::search::{
    query::Query,
    tests::recorded::{Recorded, Texts, check_refused, parsed},
};

fn recorded() -> Recorded {
    serde_json::from_str(include_str!("tests/found.json")).unwrap()
}

/// The recorded texts, in one segment for every five of them.
#[fixture]
fn texts() -> Texts {
    let filters = json!({
        "sy": {"type": "synonym_graph", "synonyms": ["ab, a b", "cd, c d, d a b"]},
        "st": {"type": "stop", "stopwords": ["d"]},
        "s1": {"type": "synonym", "synonyms": ["a, b"]},
    });
    let analyzers = json!({
        "g": {"tokenizer": "standard", "filter": ["sy"]},
        "s": {"tokenizer": "standard", "filter": ["st"]},
        "y": {"tokenizer": "standard", "filter": ["s1", "st"]},
    });
    let properties = json!({
        "t": {"type": "text"}, "u": {"type": "text", "analyzer": "s"},
        "p": {"type": "text", "index_prefixes": {}}, "k": {"type": "keyword"},
        "f": {"type": "text", "index_options": "freqs"}, "al": {"type": "alias", "path": "t"},
        "m": {"type": "match_only_text"}, "sa": {"type": "search_as_you_type"},
        "n": {"type": "text", "index": false},
    });
    let body = json!({
        "settings": {"analysis": {"filter": filters, "analyzer": analyzers}},
        "mappings": {"properties": properties},
    });
    Texts::new(&body, &recorded().texts, &["t", "u", "p", "k", "f"])
}

/// The `intervals` query of `field`s and their rules.
fn asked(query: &Value) -> Value {
    json!({"intervals": query})
}

#[rstest]
fn rules_find_what_opensearch_finds(texts: Texts) {
    for answer in recorded().answers {
        let query = asked(&json!({"t": answer.query}));
        assert_eq!(texts.found(&query), answer.rounded(), "{query}");
        if let Some(shown) = answer.shown {
            assert_eq!(texts.shown(&query), shown, "{query}");
        }
    }
}

#[test]
fn queries_are_refused_as_in_opensearch() {
    check_refused(include_str!("tests/refused.json"), |query| {
        format!("{{\"intervals\": {query}}}")
    });
}

#[rstest]
fn a_score_is_explained(texts: Texts) {
    let query = json!({"t": {"match": {"query": "a b", "max_gaps": 0}, "boost": 2}});
    let (matches, tree) = texts.explained(&asked(&query), "2");

    assert!(matches);
    assert_eq!(tree["value"], 1.5);
    let parts = tree["details"].as_array().unwrap().iter();
    let parts: Vec<String> = parts
        .map(|part| format!("{} {}", part["value"], part["description"]))
        .collect();
    assert_eq!(
        parts,
        [
            "2.0 \"w, weight of this function\"",
            "1.0 \"k, pivot feature value that would give a score contribution equal to w/2\"",
            "3.0 \"S, the sloppy frequency of the interval query t:MAXGAPS/0(UNORDERED(a,b))\"",
        ]
    );
}

#[rstest]
#[case::with_the_words("21")]
#[case::without("1")]
fn a_document_without_the_places_is_explained(texts: Texts, #[case] id: &str) {
    let query = json!({"t": {"match": {"query": "a b", "max_gaps": 0}}});
    let (matches, tree) = texts.explained(&asked(&query), id);

    assert!(!matches);
    assert_eq!(tree["description"], "no matching intervals");
}

/// Wherever they are, not only where the rule finds them.
#[rstest]
#[case::words(json!({"match": {"query": "a b", "max_gaps": 0}}), 2, "a b")]
#[case::pattern(json!({"wildcard": {"pattern": "?c"}}), 21, "bc")]
#[case::fuzzy(json!({"fuzzy": {"term": "xbc", "fuzziness": 1}}), 21, "bc")]
fn the_words_are_marked(texts: Texts, #[case] rule: Value, #[case] id: usize, #[case] words: &str) {
    let text = &recorded().texts[id];
    let expected: Vec<String> = text
        .split(' ')
        .map(|word| {
            if words.split(' ').any(|marked| marked == word) {
                format!("<{word}>")
            } else {
                word.to_owned()
            }
        })
        .collect();
    assert_eq!(
        texts.marked(&asked(&json!({"t": rule})), &id.to_string()),
        expected.join(" ")
    );
}

/// The starts of words that `index_prefixes` keeps find what a look at every word finds.
#[rstest]
#[case::kept("bc")]
#[case::shorter("b")]
#[case::unknown("x")]
#[case::longer_than_a_word("abcde")]
fn a_prefix_is_found_among_the_kept_ones(texts: Texts, #[case] prefix: &str) {
    let rule = json!({"prefix": {"prefix": prefix}});
    assert_eq!(
        texts.found(&asked(&json!({"p": rule}))),
        texts.found(&asked(&json!({"t": rule})))
    );
}

/// As in OpenSearch, no text at all stands for the kept starts, which a word of one letter does not have.
#[rstest]
fn an_empty_prefix_is_that_of_longer_words(texts: Texts) {
    let of = |rule: Value| texts.found(&asked(&json!({"p": rule})));
    assert_eq!(
        of(json!({"prefix": {"prefix": ""}})),
        of(json!({"wildcard": {"pattern": "??*"}}))
    );
}

#[test]
fn a_query_names_every_field_it_reads() {
    let inner = json!({"match": {"query": "a", "use_field": "u"}});
    let prefix = json!({"prefix": {"prefix": "a", "use_field": "p"}});
    let query = json!({"t": {"all_of": {"intervals": [inner], "filter": {"before": prefix}}}});
    let Query::Intervals(query) = parsed(&asked(&query)) else {
        panic!("no intervals");
    };
    assert_eq!(query.fields(), ["t", "u", "p"]);
}

#[rstest]
fn an_alias_is_its_field(texts: Texts) {
    let on = |field: &str| texts.found(&asked(&json!({field: {"match": {"query": "a bc"}}})));
    assert_eq!(on("al"), on("t"));
    let used = |field: &str| {
        let filter = json!({"after": {"match": {"query": "c", "use_field": field}}});
        texts.found(&asked(
            &json!({"u": {"match": {"query": "a", "use_field": field, "filter": filter}}}),
        ))
    };
    assert_ne!(used("t"), "");
    assert_eq!(used("al"), used("t"));
}

#[rstest]
#[case::unknown_field(json!({"zz": {"match": {"query": "a"}}}), "")]
#[case::unknown_field_of_a_part(json!({"t": {"any_of": {"intervals": [
    {"match": {"query": "a"}}, {"match": {"query": "a", "use_field": "zz"}},
]}}}), "")]
#[case::keyword(
    json!({"k": {"match": {"query": "a"}}}),
    "! failed to create query: Can only use interval queries on text fields - not on [k] which is of type [keyword]"
)]
#[case::no_positions(
    json!({"f": {"match": {"query": "a"}}}),
    "! failed to create query: Cannot create intervals over field [f] with no positions indexed"
)]
#[case::metadata(
    json!({"_id": {"match": {"query": "a"}}}),
    "! failed to create query: Can only use interval queries on text fields - not on [_id] which is of type [_id]"
)]
#[case::text_with_its_own_fields(
    json!({"sa": {"match": {"query": "a"}}}),
    "! failed to create query: Can only use interval queries on text fields - not on [sa] which is of type [search_as_you_type]"
)]
#[case::text_to_match_only(
    json!({"m": {"match": {"query": "a"}}}),
    "! failed to create query: Cannot create intervals over field [m] with no positions indexed"
)]
#[case::not_indexed(
    json!({"n": {"match": {"query": "a"}}}),
    "! failed to create query: Cannot create intervals over field [n] with no positions indexed"
)]
#[case::pattern_without_positions(
    json!({"f": {"wildcard": {"pattern": "a*"}}}),
    "! failed to create query: Cannot create intervals over field [f] with no positions indexed"
)]
#[case::too_many_words(
    json!({"t": {"wildcard": {"pattern": "?", "max_expansions": 3}}}),
    "! Automaton [?] expanded to too many terms (limit 3)"
)]
#[case::too_many_expansions(
    json!({"t": {"wildcard": {"pattern": "a", "max_expansions": 1025}}}),
    "! failed to create query: maxExpansions [1025] cannot be greater than BooleanQuery.getMaxClauseCount [1024]"
)]
fn what_a_field_cannot_answer(texts: Texts, #[case] query: Value, #[case] found: &str) {
    assert_eq!(texts.found(&asked(&query)), found);
}

#[rstest]
fn as_many_expansions_as_clauses(texts: Texts) {
    let rule = json!({"wildcard": {"pattern": "a", "max_expansions": 1024}});
    assert_eq!(
        texts.found(&asked(&json!({"t": rule}))),
        texts.found(&asked(&json!({"t": {"match": {"query": "a"}}})))
    );
}

/// A pattern stands for 128 words where it does not say how many.
#[rstest]
#[case::prefix(json!({"prefix": {"prefix": "zz"}}), "zz*")]
#[case::fuzzy(json!({"fuzzy": {"term": "zz", "fuzziness": 2, "prefix_length": 2}}), "zz")]
fn words_without_a_limit(texts: Texts, #[case] rule: Value, #[case] shown: &str) {
    let word = |at: u8| {
        format!(
            "zz{}{}",
            char::from(b'a' + at / 13),
            char::from(b'a' + at % 13)
        )
    };
    let mut words: Vec<String> = (0..128).map(word).collect();
    texts.write("50", &json!({"t": words}));
    let query = json!({"t": rule});
    assert_eq!(texts.found(&asked(&query)), "50:0.99225");

    words.push(word(128));
    texts.write("50", &json!({"t": words}));
    assert_eq!(
        texts.found(&asked(&query)),
        format!("! Automaton [{shown}] expanded to too many terms (limit 128)")
    );
}

/// As in OpenSearch, the limit is that of a segment.
#[rstest]
#[case::prefix(json!({"prefix": {"prefix": "zz"}}))]
#[case::fuzzy(json!({"fuzzy": {"term": "zz", "fuzziness": 2, "prefix_length": 2}}))]
fn words_of_several_segments(texts: Texts, #[case] rule: Value) {
    let words = |from: char| -> Vec<String> {
        let ways = (from..='z')
            .take(5)
            .flat_map(|a| ('a'..='z').map(move |b| (a, b)));
        ways.map(|(a, b)| format!("zz{a}{b}")).take(100).collect()
    };
    texts.write("50", &json!({"t": words('a')}));
    texts.write("51", &json!({"t": words('k')}));
    assert_eq!(
        texts.found(&asked(&json!({"t": rule}))),
        "50:0.99010 51:0.99010"
    );
}

/// `count` words, each its own.
fn distinct(count: usize) -> String {
    let words: Vec<String> = (0..count).map(|word| format!("w{word}")).collect();
    words.join(" ")
}

const TOO_MANY_CLAUSES: &str =
    "! Query contains too many nested clauses; maxClauseCount is set to 1024";

/// The numbers are those at which OpenSearch starts to refuse.
#[rstest]
#[case::words(json!({"query": distinct(1025)}), "")]
#[case::one_word_more(json!({"query": distinct(1026)}), TOO_MANY_CLAUSES)]
#[case::each_order(json!({"query": distinct(9), "mode": "unordered_no_overlap"}), "")]
#[case::each_order_of_more(json!({"query": distinct(10), "mode": "unordered_no_overlap"}), TOO_MANY_CLAUSES)]
fn many_words(texts: Texts, #[case] rule: Value, #[case] found: &str) {
    assert_eq!(texts.found(&asked(&json!({"t": {"match": rule}}))), found);
}

#[rstest]
#[case::few(6, "")]
#[case::many_clauses(7, TOO_MANY_CLAUSES)]
#[case::still_1024_ways(10, TOO_MANY_CLAUSES)]
#[case::more_ways(11, "! failed to create query: Too many disjunctions to expand")]
fn alternatives_of_two_lengths(texts: Texts, #[case] parts: usize, #[case] found: &str) {
    let part = |at: usize| {
        let long = format!("b{at} c{at}");
        json!({"any_of": {"intervals": [
            {"match": {"query": format!("a{at}")}}, {"match": {"query": long}},
        ]}})
    };
    let parts: Vec<Value> = (0..parts).map(part).collect();
    let rule = json!({"max_gaps": 0, "mode": "ordered", "intervals": parts});
    assert_eq!(texts.found(&asked(&json!({"t": {"all_of": rule}}))), found);
}

/// Which places a script takes is in the compat tests (`definition_scripts.rs`).
#[rstest]
fn a_script_among_rules(texts: Texts) {
    let filter = json!({"script": {"source": "interval.end < 100"}});
    let query = |filter: Option<&Value>| {
        let mut rule = json!({"query": "a b", "ordered": true});
        if let Some(filter) = filter {
            rule["filter"] = filter.clone();
        }
        asked(&json!({"t": {"match": rule}}))
    };
    assert_eq!(
        texts.found(&query(Some(&filter))),
        texts.found(&query(None))
    );
    assert_eq!(
        texts.shown(&query(Some(&filter))),
        "t:FILTER(interval.end < 100)(ORDERED(a,b))"
    );
    let none = json!({"script": {"source": "false"}});
    assert_ne!(texts.found(&query(Some(&none))), texts.found(&query(None)));
}

/// An analyzer that the index does not have fails a wildcard, and not a prefix.
#[rstest]
fn a_prefix_takes_the_analyzer_of_its_field_for_one_that_is_not_there(texts: Texts) {
    let of = |options: Value| texts.found(&asked(&json!({"t": options})));
    let known = of(json!({"prefix": {"prefix": "a"}}));
    assert!(known.contains(':'), "{known}");
    let unknown = of(json!({"prefix": {"prefix": "a", "analyzer": "nope"}}));
    assert_eq!(unknown, known);
    let refused = of(json!({"wildcard": {"pattern": "a*", "analyzer": "nope"}}));
    assert!(refused.starts_with("! "), "{refused}");
}

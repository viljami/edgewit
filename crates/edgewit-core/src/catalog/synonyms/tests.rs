use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    error::IndexError,
    synonyms::{FILE, Rule},
};

/// An index whose analyzer `find` reads the set `set`.
fn index(name: &str, set: &str) -> IndexMeta {
    let body = json!({
        "settings": {"analysis": {
            "filter": {"words": {"type": "synonym", "synonyms_set": set}},
            "analyzer": {"find": {"tokenizer": "standard", "filter": ["words"]}},
        }},
        "mappings": {"properties": {"t": {"type": "text", "search_analyzer": "find"}}},
    });
    let parsed = CreateBody::read(body.to_string().as_bytes()).unwrap();
    IndexMeta {
        settings: parsed.settings,
        mappings: parsed.mappings,
        ..IndexMeta::new(name).unwrap()
    }
}

fn put(catalog: &Catalog, set: &str, synonyms: &str) -> Result<Vec<String>, IndexError> {
    let rules = vec![Rule::new("r", synonyms)?];
    let changed = catalog.change_synonyms(set, |sets| sets.put(set, rules))?;
    Ok(changed.indices)
}

/// A catalog with the sets `s` and `other`, and the indices `a` and `b` that read `s`.
fn catalog() -> (Catalog, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    put(&catalog, "s", "tv, television").unwrap();
    put(&catalog, "other", "tv, telly").unwrap();
    catalog.create(index("a", "s")).unwrap();
    catalog.create(index("b", "s")).unwrap();
    (catalog, dir)
}

/// What the analyzer `find` of the index `name` makes of `tv`.
fn tv(catalog: &Catalog, name: &str) -> Vec<String> {
    let meta = catalog.get(name).unwrap();
    let analyzer = meta.mappings.analyzers.analyzer("find").unwrap();
    let tokens = analyzer.analyze("tv").into_iter();
    tokens.map(|token| token.text).collect()
}

fn set_analysis(catalog: &Catalog, name: &str, key: &str, value: &Value) -> Result<(), IndexError> {
    catalog.update(&[name.to_owned()], |meta| {
        meta.settings.analysis.set(key, value);
        meta.rebuild_analyzers()
    })
}

#[test]
fn indices_read_their_sets() {
    let (catalog, dir) = catalog();
    catalog.create(index("c", "other")).unwrap();
    assert_eq!(tv(&catalog, "a"), ["tv", "television"]);

    let changed = put(&catalog, "s", "tv, tele").unwrap();

    assert_eq!(changed, ["a", "b"]);
    let read = |catalog: &Catalog| ["a", "b", "c"].map(|name| tv(catalog, name).join(" "));
    assert_eq!(read(&catalog), ["tv tele", "tv tele", "tv telly"]);
    assert_eq!(
        read(&Catalog::open(dir.path()).unwrap()),
        ["tv tele", "tv tele", "tv telly"]
    );
}

/// The backing indices of a data stream would each have 10,000 rules otherwise.
#[test]
fn indices_with_the_same_definitions_share_their_analyzers() {
    let (catalog, dir) = catalog();
    let shared = |catalog: &Catalog| {
        let of = |name: &str| catalog.get(name).unwrap().mappings.analyzers;
        Arc::ptr_eq(&of("a"), &of("b"))
    };
    assert!(shared(&catalog), "after creating them");
    put(&catalog, "s", "tv, tele").unwrap();
    assert!(shared(&catalog), "after a change of the set");
    assert!(
        shared(&Catalog::open(dir.path()).unwrap()),
        "after a restart"
    );

    catalog
        .update(&["b".to_owned()], |meta| {
            meta.settings
                .analysis
                .set("filter.words.synonyms_set", &json!("other"));
            meta.rebuild_analyzers()
        })
        .unwrap();
    put(&catalog, "s", "tv, box").unwrap();
    assert!(!shared(&catalog), "with other sets");
    assert_eq!(tv(&catalog, "a"), ["tv", "box"]);
    assert_eq!(tv(&catalog, "b"), ["tv", "telly"]);
}

#[test]
fn a_change_to_a_set_that_does_not_exist_is_refused() {
    let (catalog, _dir) = catalog();
    let key = "filter.words.synonyms_set";

    let refused = set_analysis(&catalog, "a", key, &json!("none"));

    assert_eq!(
        refused,
        Err(IndexError::illegal_argument(
            "the synonyms set [none] does not exist: create it first with PUT /_synonyms/none"
        ))
    );
    set_analysis(&catalog, "a", key, &json!("other")).unwrap();
    assert_eq!(tv(&catalog, "a"), ["tv", "telly"]);
}

/// A rule of `n` equal words lets one stand for another `n * (n - 1)` times. Reading it took minutes, and writes wait for it.
#[test]
fn a_rule_has_a_limited_number_of_equal_words() {
    let (catalog, _dir) = catalog();
    let equal = |count: usize| {
        let words: Vec<String> = (0..count).map(|at| format!("w{at}")).collect();
        format!("tv, {}", words.join(", "))
    };

    let refused = put(&catalog, "s", &equal(1000)).unwrap_err();

    let refused = format!("{refused:?}");
    assert!(refused.contains("more than 1000000 times"), "{refused}");
    assert_eq!(tv(&catalog, "a"), ["tv", "television"]);
    assert_eq!(put(&catalog, "s", &equal(999)).unwrap(), ["a", "b"]);
    assert_eq!(tv(&catalog, "a").len(), 1000);
}

#[test]
fn a_word_that_two_rules_give_is_there_once() {
    let (catalog, _dir) = catalog();
    let rules = ["tv, telly, telly", "telly, box, tv"].iter().enumerate();
    let rules: Result<_, _> = rules
        .map(|(id, rule)| Rule::new(&id.to_string(), rule))
        .collect();
    let rules = rules.unwrap();
    let changed = catalog.change_synonyms("s", |sets| sets.put("s", rules));
    changed.unwrap();
    assert_eq!(tv(&catalog, "a"), ["tv", "telly", "box"]);
}

/// Restoring a snapshot's global state replaces the file of the sets: an index that uses a set must still open, and take
/// other changes.
#[rstest]
#[case::set_gone(r#"{"other":[]}"#)]
#[case::rules_that_do_not_fit(r#"{"s":[{"id":"r","synonyms":"tv, ."}],"other":[]}"#)]
fn an_index_that_cannot_use_its_set_has_no_synonyms(#[case] file: &str) {
    let (catalog, dir) = catalog();
    std::fs::write(dir.path().join(FILE), file).unwrap();

    catalog.reload().unwrap();

    assert_eq!(tv(&catalog, "a"), ["tv"]);
    catalog
        .update(&["a".to_owned()], |meta| {
            meta.closed = true;
            Ok(())
        })
        .unwrap();
    put(&catalog, "other", "x, y").unwrap();
    catalog.create(index("c", "other")).unwrap();
    assert_eq!(tv(&catalog, "a"), ["tv"]);
    assert_eq!(put(&catalog, "s", "tv, box").unwrap(), ["a", "b"]);
    assert_eq!(tv(&catalog, "a"), ["tv", "box"]);
}

/// A failure leaves the file and the searches as they were.
#[test]
fn a_change_that_cannot_be_written_changes_nothing() {
    let (catalog, dir) = catalog();
    let blocked = dir.path().join(FILE);
    std::fs::remove_file(&blocked).unwrap();
    std::fs::create_dir(&blocked).unwrap();

    assert!(put(&catalog, "s", "tv, box").is_err());

    assert_eq!(tv(&catalog, "a"), ["tv", "television"]);
    assert_eq!(
        catalog.synonyms().rule("s", "r").unwrap().synonyms,
        "tv, television"
    );
}

//! Document- and field-level security on searches: hidden documents and fields are nowhere in the answer.

use std::{collections::BTreeMap, sync::Arc};

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{FieldRule, Mask, Masked, Restriction, Restrictions, apply, restrict_meta};
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::IndexError,
    json_tree,
    mapping::{MappingUpdate, Mappings},
    search::{self, query, request},
    shard::Change,
};

mod aggregated;
mod joined;
mod masked;
mod masks;
mod scripted;

/// The rule of `fls` lists separated by `|`, their entries by `,`.
fn rule(fls: &str) -> FieldRule {
    let fls: Vec<Vec<String>> = fls
        .split('|')
        .map(|entries| entries.split(',').map(str::to_owned).collect())
        .collect();
    FieldRule::new(&fls)
}

#[rstest]
#[case::shown("title,user.*", &["title", "title.keyword", "user.name"], &["ssn", "user", "titles"])]
#[case::hidden("~ssn,~user.secret", &["title", "user.name", "ssnx"], &["ssn", "user.secret", "user.secret.deep"])]
#[case::wildcard("~sec*", &["title"], &["secret", "second.x"])]
#[case::any_rule_shows("title|~ssn", &["title", "body"], &["ssn"])]
fn a_rule_names_fields_and_what_is_under_them(
    #[case] fls: &str,
    #[case] shown: &[&str],
    #[case] hidden: &[&str],
) {
    let rule = rule(fls);

    for path in shown {
        assert!(rule.shows(path), "{path} is shown");
    }
    for path in hidden {
        assert!(!rule.shows(path), "{path} is hidden");
    }
}

#[test]
fn hidden_fields_leave_the_source_and_empty_objects_go() {
    let source = json!({
        "title": "t",
        "ssn": "123",
        "user": {"name": "kirk", "secret": "x"},
        "tags": [{"secret": 1}, {"name": "a"}],
        "vault": {"secret": "y"},
        "empty": {}
    });
    let Value::Object(source) = source else {
        unreachable!()
    };

    let shown = rule("~ssn,~*.secret").source(source);

    assert_eq!(
        Value::Object(shown),
        json!({"title": "t", "user": {"name": "kirk"}, "tags": [{"name": "a"}], "empty": {}})
    );
}

#[test]
fn hidden_fields_leave_the_mappings() {
    let mappings = Mappings::parse(&json!({"properties": {
        "title": {"type": "text", "fields": {"keyword": {"type": "keyword"}}},
        "body": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "user": {"properties": {"secret": {"type": "keyword"}}},
        "n": {"type": "long"}
    }}))
    .unwrap();

    let shown = rule("~body,~title.keyword,~user.secret").mappings(&mappings);

    assert_eq!(
        serde_json::to_value(&shown.properties).unwrap(),
        json!({"title": {"text": {}}, "n": "long"})
    );
}

/// A search of the field itself finds every value in it, so one with a hidden part is hidden whole.
#[rstest]
#[case::everything_shown("title|~title", true)]
#[case::another_field_hidden("~title,~fl,~flute.x,~flat2*", true)]
#[case::shown_by_name("flat", true)]
#[case::hidden_by_name("~flat", false)]
#[case::part_hidden("~flat.secret", false)]
#[case::deep_part_hidden("~flat.a.secret", false)]
#[case::parts_hidden("~flat.*", false)]
#[case::any_name_hidden("~*secret", false)]
#[case::start_hidden("~flat*x", false)]
#[case::only_a_part_shown("flat.open", false)]
#[case::shown_whole_by_another_rule("~flat.secret|flat", true)]
fn a_flat_object_is_searched_whole_or_not_at_all(#[case] fls: &str, #[case] expected: bool) {
    let mappings = Mappings::parse(&json!({"properties": {
        "title": {"type": "keyword"}, "flat": {"type": "flat_object"},
    }}))
    .unwrap();
    let shown = rule(fls).mappings(&mappings);
    assert_eq!(shown.properties.contains_key("flat"), expected);
}

/// An engine with index `people`: two documents of `kirk` and one of `spock`, each with a secret `ssn`.
struct People {
    _dir: TempDir,
    engine: Engine,
}

impl People {
    fn search(&self, body: &Value, restriction: Restriction) -> search::SearchResult {
        self.search_in("people", body, restriction)
    }

    fn search_in(
        &self,
        index: &str,
        body: &Value,
        restriction: Restriction,
    ) -> search::SearchResult {
        self.try_search_in(index, body, restriction).unwrap()
    }

    fn try_search_in(
        &self,
        index: &str,
        body: &Value,
        restriction: Restriction,
    ) -> Result<search::SearchResult, IndexError> {
        let (targets, filters) = self.engine.search_targets(index).unwrap();
        let restrictions = Restrictions::from([(index.to_owned(), restriction)]);
        let (targets, filters) = apply(targets, filters, &restrictions);
        let node = json_tree::parse(&body.to_string()).unwrap();
        let mut parsed = request::search(Some(&node), None, None).unwrap();
        parsed.filters = filters;
        search::search(&targets, &parsed)
    }
}

#[fixture]
fn people() -> People {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("people").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "owner": {"type": "keyword"},
        "ssn": {"type": "keyword"},
        "note": {"type": "text"},
        "age": {"type": "long", "ignore_malformed": true}
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    for (id, owner, ssn) in [
        ("1", "kirk", "111"),
        ("2", "spock", "222"),
        ("3", "kirk", "333"),
    ] {
        let (_, shard) = engine.index_for("people", id).unwrap();
        let source =
            json!({"owner": owner, "ssn": ssn, "note": format!("note of {owner}")}).to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }
    engine.refresh("people").unwrap();
    People { _dir: dir, engine }
}

fn owner(name: &str) -> query::Query {
    query::Query::Term {
        field: "owner".to_owned(),
        value: json!(name),
        boost: 1.0,
    }
}

fn hidden_ssn() -> Restriction {
    Restriction::new(Vec::new(), &[vec!["~ssn".to_owned()]])
}

fn ids(result: &search::SearchResult) -> Vec<&str> {
    let mut ids: Vec<&str> = result
        .hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[rstest]
fn the_query_leaves_other_documents_out(people: People) {
    let only_kirk = Restriction::new(vec![owner("kirk")], &[]);
    let kirk_or_spock = Restriction::new(vec![owner("kirk"), owner("spock")], &[]);

    let restricted = people.search(
        &json!({"aggs": {"o": {"terms": {"field": "owner"}}}}),
        only_kirk,
    );
    let either = people.search(&json!({}), kirk_or_spock);

    assert_eq!(ids(&restricted), ["1", "3"]);
    assert_eq!(restricted.total, Some((2, true)));
    assert_eq!(
        restricted.aggregations.unwrap()["o"]["buckets"],
        json!([{"key": "kirk", "doc_count": 2}])
    );
    assert_eq!(ids(&either), ["1", "2", "3"]);
}

#[rstest]
#[case::term(json!({"query": {"term": {"ssn": "111"}}}))]
#[case::exists(json!({"query": {"exists": {"field": "ssn"}}}))]
#[case::query_string(json!({"query": {"query_string": {"query": "111"}}}))]
#[case::query_string_field(json!({"query": {"query_string": {"query": "ssn:111"}}}))]
#[case::multi_match(json!({"query": {"multi_match": {"query": "111", "fields": ["*"]}}}))]
#[case::prefix(json!({"query": {"prefix": {"ssn": "1"}}}))]
fn a_hidden_field_matches_nothing(people: People, #[case] body: Value) {
    assert_eq!(people.search(&body, hidden_ssn()).hits, Vec::<Value>::new());
}

/// A role can leave documents out by a field that it hides too.
#[rstest]
fn the_query_reads_hidden_fields(people: People) {
    let without = query::Query::Bool(query::Bool {
        must_not: vec![query::Query::Term {
            field: "ssn".to_owned(),
            value: json!("111"),
            boost: 1.0,
        }],
        boost: 1.0,
        ..query::Bool::default()
    });
    let restriction = || Restriction::new(vec![without.clone()], &[vec!["~ssn".to_owned()]]);
    let nothing = json!({"query": {"term": {"ssn": "222"}}});

    let every = people.search(&json!({}), restriction());

    assert_eq!(ids(&every), ["2", "3"]);
    assert_eq!(every.total, Some((2, true)));
    assert!(people.search(&nothing, restriction()).hits.is_empty());
}

/// `_ignored` names fields, also those that a rule hides.
#[rstest]
#[case::term(json!({"term": {"_ignored": "age"}}))]
#[case::wildcard(json!({"wildcard": {"_ignored": "a*"}}))]
#[case::exists(json!({"exists": {"field": "_ignored"}}))]
#[case::query_string(json!({"query_string": {"query": "_ignored:age"}}))]
#[case::multi_match(json!({"multi_match": {"query": "age", "fields": ["_ig*"]}}))]
fn queries_do_not_tell_what_was_ignored(people: People, #[case] query: Value) {
    let (_, shard) = people.engine.index_for("people", "4").unwrap();
    let source = json!({"age": "old"}).to_string();
    shard.write("4", |_| Ok(Change::Index(source))).unwrap();
    people.engine.refresh("people").unwrap();
    let body = json!({"query": query});

    assert_eq!(ids(&people.search(&body, Restriction::default())), ["4"]);
    assert!(people.search(&body, hidden_ssn()).hits.is_empty());
}

#[rstest]
fn a_hidden_field_is_in_no_hit_part(people: People) {
    let body = json!({
        "query": {"bool": {"must": {"ids": {"values": ["1"]}}, "should": {"match": {"ssn": "111"}}}},
        "fields": ["*"],
        "docvalue_fields": ["ssn"],
        "highlight": {"fields": {"*": {}}},
        "aggs": {
            "s": {"terms": {"field": "ssn"}},
            "by": {"terms": {"field": "owner"}, "aggs": {"top": {"top_hits": {}}}}
        }
    });

    let result = people.search(&body, hidden_ssn());
    let hit = &result.hits[0];
    let aggs = result.aggregations.unwrap();

    assert_eq!(
        hit["_source"],
        json!({"owner": "kirk", "note": "note of kirk"})
    );
    assert_eq!(
        hit["fields"],
        json!({"owner": ["kirk"], "note": ["note of kirk"]})
    );
    assert_eq!(aggs["s"]["buckets"], json!([]));
    assert_eq!(
        aggs["by"]["buckets"][0]["top"]["hits"]["hits"][0]["_source"],
        json!({"owner": "kirk", "note": "note of kirk"})
    );
    assert!(!hit.to_string().contains("111"), "{hit}");
}

#[rstest]
fn an_alias_filter_and_the_query_both_apply(people: People) {
    let (targets, mut filters) = people.engine.search_targets("people").unwrap();
    filters.insert(
        "people".to_owned(),
        query::Query::Ids {
            values: vec!["1".to_owned(), "2".to_owned()],
            boost: 1.0,
        },
    );
    let restrictions: Restrictions = BTreeMap::from([(
        "people".to_owned(),
        Restriction::new(vec![owner("kirk")], &[]),
    )]);

    let (targets, filters) = apply(targets, filters, &restrictions);
    let node = json_tree::parse("{}").unwrap();
    let mut parsed = request::search(Some(&node), None, None).unwrap();
    parsed.filters = filters;
    let result = search::search(&targets, &parsed).unwrap();

    assert_eq!(ids(&result), ["1"]);
}

/// `ssn` under another name, `n`, too.
fn also_named(mut meta: IndexMeta) -> IndexMeta {
    let update = json!({"properties": {
        "n": {"type": "alias", "path": "ssn"},
        "o": {"properties": {"n": {"type": "alias", "path": "ssn"}, "own": {"type": "alias", "path": "owner"}}},
    }});
    let update = MappingUpdate::parse(&update).unwrap();
    meta.mappings.merge(&update).unwrap();
    meta
}

#[derive(Debug)]
struct MaskSsn;

impl Mask for MaskSsn {
    fn masks(&self, path: &str) -> bool {
        path == "ssn"
    }

    fn masks_in(&self, _: &str) -> bool {
        false
    }

    fn mask(&self, path: &str, _: &str) -> Option<String> {
        self.masks(path).then(|| "masked".to_owned())
    }
}

#[rstest]
#[case::hidden(hidden_ssn())]
#[case::masked(Restriction { masks: Some(Masked(Arc::new(MaskSsn))), ..Restriction::default() })]
fn a_restricted_field_has_no_other_name(people: People, #[case] restriction: Restriction) {
    let meta = also_named(people.engine.catalog().get("people").unwrap());
    let restrictions = Restrictions::from([("people".to_owned(), restriction)]);

    let seen = restrict_meta(meta, &restrictions).mappings;

    assert_eq!(seen.aliases(), [("o.own".to_owned(), "owner")]);
}

/// The columns of `nested` objects have what a user sees who sees every value.
#[rstest]
#[case::some_documents(Restriction::new(vec![query::Query::MatchNone], &[]), true)]
#[case::hidden(hidden_ssn(), false)]
#[case::masked(Restriction { masks: Some(Masked(Arc::new(MaskSsn))), ..Restriction::default() }, false)]
fn a_role_may_leave_every_value(
    people: People,
    #[case] restriction: Restriction,
    #[case] expected: bool,
) {
    let meta = people.engine.catalog().get("people").unwrap();
    assert!(meta.mappings.shows_all_values());
    let restrictions = Restrictions::from([("people".to_owned(), restriction)]);
    let seen = restrict_meta(meta, &restrictions).mappings;
    assert_eq!(seen.shows_all_values(), expected);
    assert_eq!(seen.searched().shows_all_values(), expected);
}

/// Else a role that leaves documents out by the other name would show them.
#[rstest]
#[case::hidden(&["~ssn"], None)]
#[case::masked(&[], Some(Masked(Arc::new(MaskSsn))))]
fn the_query_reads_the_other_name_of_a_restricted_field(
    people: People,
    #[case] fls: &[&str],
    #[case] masks: Option<Masked>,
) {
    let (meta, shard) = people.engine.index_for("people", "1").unwrap();
    let rules: Vec<_> = fls.iter().map(|&field| vec![field.to_owned()]).collect();
    let without = query::Query::Bool(query::Bool {
        must_not: vec![query::Query::Term {
            field: "n".to_owned(),
            value: json!("111"),
            boost: 1.0,
        }],
        boost: 1.0,
        ..query::Bool::default()
    });
    let restriction = Restriction {
        masks,
        ..Restriction::new(vec![without], &rules)
    };
    let restrictions = Restrictions::from([("people".to_owned(), restriction)]);

    let targets = vec![(also_named(meta), shard)];
    let (targets, filters) = apply(targets, BTreeMap::new(), &restrictions);
    let node = json_tree::parse("{}").unwrap();
    let mut parsed = request::search(Some(&node), None, None).unwrap();
    parsed.filters = filters;

    assert_eq!(ids(&search::search(&targets, &parsed).unwrap()), ["2", "3"]);
}

/// A search that groups by a masked field is refused by its name, and `other.ssn` would not be one.
#[rstest]
fn a_masked_index_has_no_other_name_for_a_flat_object(people: People) {
    let mut meta = people.engine.catalog().get("people").unwrap();
    let update = json!({"properties": {
        "flat": {"type": "flat_object"},
        "other": {"type": "alias", "path": "flat"},
        "own": {"type": "alias", "path": "owner"},
    }});
    let update = MappingUpdate::parse(&update).unwrap();
    meta.mappings.merge(&update).unwrap();
    let masks = Some(Masked(Arc::new(MaskSsn)));
    let restriction = Restriction {
        masks,
        ..Restriction::default()
    };
    let restrictions = Restrictions::from([("people".to_owned(), restriction)]);

    let seen = restrict_meta(meta, &restrictions).mappings;

    assert_eq!(seen.aliases(), [("own".to_owned(), "owner")]);
}

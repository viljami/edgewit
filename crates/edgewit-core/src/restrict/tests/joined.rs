//! What a role hides stays hidden from the queries and aggregations that go from a document to its relatives (ADR 0232).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{People, Restriction, ids, owner, people};
use crate::{catalog::IndexMeta, mapping::Mappings, shard::Change};

/// `posts` beside `people`: a question of `kirk`, with an answer of `kirk` and one of `spock`.
#[fixture]
fn posts(people: People) -> People {
    let mut meta = IndexMeta::new("posts").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "j": {"type": "join", "relations": {"q": "a"}},
        "owner": {"type": "keyword"},
    }}))
    .unwrap();
    people.engine.catalog().create(meta).unwrap();
    let answer = json!({"name": "a", "parent": "1"});
    for (id, owner, relation) in [
        ("1", "kirk", json!("q")),
        ("2", "kirk", answer.clone()),
        ("3", "spock", answer),
    ] {
        let (_, shard) = people.engine.index_for("posts", id).unwrap();
        let source = json!({"owner": owner, "j": relation}).to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }
    people.engine.refresh("posts").unwrap();
    people
}

fn fields(shown: &[&str]) -> Restriction {
    let shown = shown.iter().map(|field| (*field).to_owned()).collect();
    Restriction::new(Vec::new(), &[shown])
}

#[rstest]
fn hidden_children_match_nothing(posts: People) {
    let of_spock = json!({"has_child": {"type": "a", "query": {"term": {"owner": "spock"}}, "inner_hits": {}}});
    let any = json!({"has_child": {"type": "a", "query": {"match_all": {}}, "inner_hits": {}}});
    let only_kirk = || Restriction::new(vec![owner("kirk")], &[]);
    let search = |query: &Value| posts.search_in("posts", &json!({"query": query}), only_kirk());

    assert!(search(&of_spock).hits.is_empty());
    let found = search(&any);
    assert_eq!(ids(&found), ["1"]);
    assert_eq!(
        found.hits[0]["inner_hits"]["a"]["hits"]["total"]["value"],
        1
    );
}

#[rstest]
fn hidden_parents_match_nothing(posts: People) {
    let query =
        json!({"has_parent": {"parent_type": "q", "query": {"match_all": {}}, "inner_hits": {}}});
    let only_spock = Restriction::new(vec![owner("spock")], &[]);

    let found = posts.search_in("posts", &json!({"query": query}), only_spock);

    assert!(found.hits.is_empty());
}

#[rstest]
#[case::down("kirk", "children", 1)]
#[case::up("spock", "parent", 0)]
fn hidden_relatives_are_not_counted(
    posts: People,
    #[case] name: &str,
    #[case] kind: &str,
    #[case] expected: u64,
) {
    let top = json!({"top": {"top_hits": {}}});
    let body = json!({"size": 0, "aggs": {"x": {kind: {"type": "a"}, "aggs": top}}});

    let found = posts.search_in("posts", &body, Restriction::new(vec![owner(name)], &[]));

    let shown = &found.aggregations.unwrap()["x"];
    assert_eq!(shown["doc_count"], expected);
    assert_eq!(shown["top"]["hits"]["total"]["value"], expected);
}

/// As in OpenSearch, whose hidden field of the ids has a name of its own.
#[rstest]
#[case::hidden(&["~j"], 0)]
#[case::ids_hidden(&["j", "owner"], 0)]
#[case::shown(&["j", "j#q"], 1)]
#[case::shown_by_a_pattern(&["j*"], 1)]
fn a_role_that_hides_the_field_finds_no_relatives(
    posts: People,
    #[case] shown: &[&str],
    #[case] expected: u64,
) {
    let body = json!({
        "query": {"has_child": {"type": "a", "query": {"match_all": {}}}},
        "aggs": {"x": {"children": {"type": "a"}}},
    });
    let children = json!({"query": {"parent_id": {"type": "a", "id": "1"}}});

    let found = posts.search_in("posts", &body, fields(shown));
    let children = posts.search_in("posts", &children, fields(shown));

    assert_eq!(found.total, Some((expected, true)));
    assert_eq!(found.aggregations.unwrap()["x"]["doc_count"], expected * 2);
    assert_eq!(children.total, Some((expected * 2, true)));
}

use edgewit_transform::state::State;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    error::OpenSearchError,
    plugin_list::Wanted,
    transforms::store::{Entry, Stored},
};

/// The transforms `a1`, `a2` and `b`, with their times in another order than their ids.
fn stored() -> Stored {
    let mut stored = Stored::default();
    for (id, updated_at) in [("a1", 10), ("a2", 9), ("b", 100)] {
        let entry = Entry {
            version: 0,
            seq_no: 0,
            transform: json!({"transform_id": id, "updated_at": updated_at}),
            state: State::default(),
            user: None,
        };
        stored.put(id, entry);
    }
    stored
}

fn wanted(query: &[(String, String)]) -> Result<Wanted<'_>, OpenSearchError> {
    Wanted::read(query, "transform.transform_id.keyword")
}

fn listed(query: &[(&str, &str)]) -> Value {
    let query: Vec<(String, String)> = query
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    super::listed(&wanted(&query).unwrap(), &stored()).unwrap()
}

#[rstest]
#[case(&[], &["a1", "a2", "b"], 3)]
#[case(&[("search", "a")], &["a1", "a2"], 2)]
#[case(&[("search", "a*2")], &["a2"], 1)]
#[case(&[("search", " 1 ")], &["a1"], 1)]
#[case(&[("search", "x")], &[], 0)]
#[case(&[("size", "1"), ("from", "1")], &["a2"], 3)]
#[case(&[("sortDirection", "desc")], &["b", "a2", "a1"], 3)]
#[case(&[("sortField", "transform.updated_at")], &["a2", "a1", "b"], 3)]
fn a_list_is_searched_sorted_and_cut(
    #[case] query: &[(&str, &str)],
    #[case] ids: &[&str],
    #[case] total: u64,
) {
    let answer = listed(query);
    let shown = answer["transforms"].as_array().unwrap();
    let found: Vec<&str> = shown
        .iter()
        .map(|entry| entry["_id"].as_str().unwrap())
        .collect();
    assert_eq!(
        (found.as_slice(), &answer["total_transforms"]),
        (ids, &json!(total))
    );
    assert!(shown.iter().all(|entry| entry.get("_version").is_none()));
}

#[test]
fn a_field_that_no_transform_has_cannot_sort() {
    let query = [("sortField".to_owned(), "zz".to_owned())];
    let refusal = super::listed(&wanted(&query).unwrap(), &stored()).unwrap_err();
    let reason = &refusal.body()["error"]["reason"];
    assert_eq!(reason, "No mapping found for [zz] in order to sort on");
}

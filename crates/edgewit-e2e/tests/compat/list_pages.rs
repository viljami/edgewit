//! `GET /_list`, `_list/indices` and `_list/shards`: `_cat` tables in pages.
//! <https://docs.opensearch.org/3.10/api-reference/list/index/>

use rstest::rstest;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Held by each test that reads a list: OpenSearch 3.10.1 keeps the size and the token of a request where the next one
/// overwrites them, so lists that are read at the same time get each other's pages.
static LISTS: Mutex<()> = Mutex::const_new(());

/// Five indices made one after the other, whose names sort the other way; `(prefix, names)`.
async fn five() -> (String, Vec<String>) {
    let prefix = unique_name("pages");
    let names: Vec<String> = ["e", "d", "c", "b", "a"]
        .iter()
        .map(|end| format!("{prefix}-{end}"))
        .collect();
    for name in &names {
        let settings = json!({"settings": {"number_of_shards": 2, "number_of_replicas": 1}});
        put_index(name, Some(&settings)).await;
    }
    (prefix, names)
}

async fn delete(names: &[String]) {
    for name in names {
        delete_index_quietly(name).await;
    }
}

/// The names of the indices on each page of two that `path` leads to, to the last.
async fn walked(path: &str) -> Vec<Vec<String>> {
    let mut pages = Vec::new();
    let mut from = String::new();
    loop {
        let path = format!("{path}?format=json&h=index&size=2{from}");
        let page = ok("GET", &path, None).await;
        let rows = page["indices"].as_array().unwrap();
        let names = rows
            .iter()
            .map(|row| row["index"].as_str().unwrap().to_owned());
        pages.push(names.collect());
        let Some(token) = page["next_token"].as_str() else {
            return pages;
        };
        let sort = path.contains("sort=desc").then_some("&sort=desc");
        from = format!("{}&next_token={token}", sort.unwrap_or_default());
    }
}

#[tokio::test]
async fn pages_of_indices_go_by_age() {
    let _one_at_a_time = LISTS.lock().await;
    let (prefix, names) = five().await;
    let path = format!("/_list/indices/{prefix}*");

    let pages = walked(&path).await;
    assert_eq!(pages, [&names[..2], &names[2..4], &names[4..]]);

    let newest = ok(
        "GET",
        &format!("{path}?format=json&h=index&size=2&sort=desc"),
        None,
    )
    .await;
    let token = newest["next_token"].as_str().unwrap();
    let rows = json!([{"index": names[4]}, {"index": names[3]}]);
    assert_eq!(newest["indices"], rows);
    // An index that goes between two pages takes none of the others with it.
    delete_index_quietly(&names[3]).await;
    let next = format!("{path}?format=json&h=index&size=2&sort=desc&next_token={token}");
    let rows = json!([{"index": names[2]}, {"index": names[1]}]);
    assert_eq!(ok("GET", &next, None).await["indices"], rows);
    // The page keeps its indices, whatever sorts its rows.
    let sorted = format!("{path}?format=json&h=index&size=2&s=index");
    let rows = json!([{"index": names[1]}, {"index": names[0]}]);
    assert_eq!(ok("GET", &sorted, None).await["indices"], rows);
    delete(&names).await;
}

#[tokio::test]
async fn a_page_of_text_ends_with_the_token() {
    let _one_at_a_time = LISTS.lock().await;
    let (prefix, names) = five().await;
    let [first, .., last] = names.as_slice() else {
        unreachable!()
    };

    let path = format!("/_list/indices/{prefix}*?h=index,pri,rep&v&size=4");
    let (_, page) = call("GET", &path, None).await;
    let page = page.as_str().unwrap();
    let mut lines = page.lines();
    let header = lines.next().unwrap();
    assert_eq!(
        header.split_whitespace().collect::<Vec<_>>(),
        ["index", "pri", "rep"]
    );
    assert_eq!(
        lines.next().unwrap().split_whitespace().next(),
        Some(first.as_str())
    );
    let token = lines.last().unwrap().strip_prefix("next_token ").unwrap();

    let path = format!("/_list/indices/{prefix}*?h=index&size=4&next_token={token}");
    let expected = json!(format!("{last}\nnext_token null\n"));
    assert_eq!(call("GET", &path, None).await.1, expected);
    delete(&names).await;
}

#[tokio::test]
async fn shards_keep_their_copies_together() {
    let _one_at_a_time = LISTS.lock().await;
    let (prefix, names) = five().await;
    call("POST", &format!("/{}/_close", names[1]), None).await;

    let path = format!("/_list/shards/{prefix}*,nothing?h=index,shard,prirep&format=json");
    let page = ok("GET", &path, None).await;
    assert_eq!(page["next_token"], Value::Null);
    let rows = page["shards"].as_array().unwrap();
    let open = names.iter().filter(|name| **name != names[1]);
    let expected: Vec<Value> = open
        .flat_map(|name| {
            [("0", "p"), ("0", "r"), ("1", "p"), ("1", "r")]
                .map(|(shard, copy)| json!({"index": name, "shard": shard, "prirep": copy}))
        })
        .collect();
    assert_eq!(rows, &expected);

    // A closed index is there by its name, and in the list of every shard.
    let closed = json!([{"index": names[1], "shard": "0", "prirep": "p"}]);
    let path = format!(
        "/_list/shards/{}?h=index,shard,prirep&format=json",
        names[1]
    );
    assert_eq!(ok("GET", &path, None).await["shards"][0], closed[0]);
    for path in ["/_list/shards?size=20000&", "/_cat/shards?"] {
        let (_, table) = call("GET", &format!("{path}h=index"), None).await;
        let rows = table.as_str().unwrap().lines();
        let rows = rows.filter(|row| row.trim_end() == names[1]);
        assert_eq!(rows.count(), 4, "{path}");
    }
    delete(&names).await;
}

#[rstest]
#[case::indices("/_list/indices/nothing", 404)]
#[case::indices_of_a_pattern("/_list/indices/nothing-*", 200)]
#[case::shards("/_list/shards/nothing", 200)]
#[case::shards_of_a_pattern("/_list/shards/nothing-*", 200)]
#[tokio::test]
async fn a_name_of_nothing(#[case] path: &str, #[case] status: u16) {
    let _one_at_a_time = LISTS.lock().await;
    let (answered, page) = call("GET", path, None).await;
    assert_eq!(answered.as_u16(), status, "{page}");
    if status == 200 {
        assert_eq!(page, json!("next_token null\n"));
    }
}

const TAINTED: &str = "Parameter [next_token] has been tainted and is incorrect. Please provide a valid [next_token].";

#[rstest]
#[case::no_number(
    "indices?size=x",
    "Failed to parse int parameter [size] with value [x]"
)]
#[case::none("indices?size=0", "size must be greater than zero")]
#[case::less("shards?size=-1", "size must be greater than zero")]
#[case::order("indices?sort=up", "value of sort can either be asc or desc")]
#[case::order_before_size("shards?sort=up&size=1", "value of sort can either be asc or desc")]
#[case::many_indices("indices?size=5001", "size should be less than [5000]")]
#[case::few_shards("shards?size=1999", "size should at least be [2000]")]
#[case::many_shards("shards?size=20001", "size should be less than [20000]")]
#[case::system(
    "indices?system=true",
    "parameter [system] is not supported by the [_list/indices] API"
)]
#[case::unknown(
    "shards?x=1",
    "request [/_list/shards] contains unrecognized parameter: [x]"
)]
#[case::wildcards(
    "shards?expand_wildcards=all",
    "request [/_list/shards] contains unrecognized parameter: [expand_wildcards]"
)]
#[tokio::test]
async fn a_bad_parameter_is_refused(#[case] path: &str, #[case] reason: &str) {
    let _one_at_a_time = LISTS.lock().await;
    let path = format!("/_list/{path}");
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    assert_eq!(refused("GET", &path, None).await, expected);
}

/// `MTIzfHg=` is `123|x`, `LTF8eA==` is `-1|x`, `MHwxfHg=` is `0|1|x`.
#[rstest]
#[case::text("indices?next_token=x")]
#[case::empty("indices?next_token=")]
#[case::age_below_zero("indices?next_token=LTF8eA==")]
#[case::of_shards("indices?next_token=MHwxfHg=")]
#[case::of_indices("shards?next_token=MTIzfHg=")]
#[tokio::test]
async fn a_token_of_no_page_is_refused(#[case] path: &str) {
    let _one_at_a_time = LISTS.lock().await;
    let expected = (400, "parse_exception".to_owned(), TAINTED.to_owned());
    assert_eq!(
        refused("GET", &format!("/_list/{path}"), None).await,
        expected
    );
}

#[rstest]
#[case("/_list")]
#[case("/_list/")]
#[tokio::test]
async fn list_names_its_apis(#[case] path: &str) {
    let (_, answer) = call("GET", path, None).await;
    let expected = ":\u{2011}|\n/_list/indices\n/_list/indices/{index}\n/_list/shards\n/_list/shards/{index}\n";
    assert_eq!(answer, json!(expected));
}

#[rstest]
#[case::indices("indices")]
#[case::shards("shards")]
#[tokio::test]
async fn help_shows_the_columns_of_cat(#[case] table: &str) {
    let (_, list) = call("GET", &format!("/_list/{table}?help"), None).await;
    let (_, cat) = call("GET", &format!("/_cat/{table}?help"), None).await;
    assert_eq!(list, cat);
}

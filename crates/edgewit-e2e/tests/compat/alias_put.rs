//! The requests that put one alias, by path and by body: `PUT /{index}/_alias/{name}` and its other forms. Edgewit's
//! own tests read the same list.
//! <https://docs.opensearch.org/3.10/api-reference/alias/create-alias/>

use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    ism_listed::told,
    listed::none,
};

const REQUESTS: &str = include_str!("../../../edgewit-core/src/alias/put/requests.json");

/// The aliases of the indices `{id}-a` and `{id}-b`, without the indices that have none.
async fn aliases(id: &str) -> Value {
    let Value::Object(shown) = ok("GET", &format!("/{id}-a,{id}-b/_alias"), None).await else {
        panic!("no object")
    };
    let shown = shown.into_iter().filter_map(|(index, mut meta)| {
        let aliases = meta["aliases"].take();
        (aliases != json!({})).then_some((index, aliases))
    });
    Value::Object(shown.collect::<Map<_, _>>())
}

#[tokio::test]
async fn an_alias_is_put_as_listed() {
    let id = unique_name("alias-put");
    let list: Vec<(String, String, Value)> = serde_json::from_str(REQUESTS).unwrap();
    let mut others = Vec::new();
    for (path, body, expected) in list {
        for index in ["a", "b"] {
            let index = format!("{id}-{index}");
            delete_index_quietly(&index).await;
            let body = json!({"settings": {"number_of_replicas": 0}}).to_string();
            ok("PUT", &format!("/{index}"), Some(&body)).await;
        }
        let sent = body.replace("ID", &id);
        let sent = (!sent.is_empty()).then_some(sent.as_str());
        let (status, answer) = call("PUT", &path.replace("ID", &id), sent).await;
        let found = if status == StatusCode::OK {
            assert_eq!(answer, json!({"acknowledged": true}));
            aliases(&id).await
        } else {
            told(&answer["error"])
        };
        let found = found.to_string().replace(&id, "ID");
        let found: Value = serde_json::from_str(&found).unwrap();
        if found != expected {
            others.push(format!("{path} {body}\n  {expected}\n  {found}"));
        }
    }
    for index in ["a", "b"] {
        delete_index_quietly(&format!("{id}-{index}")).await;
    }
    none(&others);
}

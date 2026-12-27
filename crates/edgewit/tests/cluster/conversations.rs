//! Conversations in a cluster (ADR 0350): every node knows them, and with security on each user only the own ones.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const API: &str = "/_plugins/_ml/memory";

/// The answer of the node at `at` to a request of `user` that works.
async fn done(
    cluster: &mut Cluster,
    (at, user): (usize, &str),
    (method, path): (Method, &str),
    body: &Value,
) -> Value {
    let (status, answer) = tried(cluster, (at, user), (method, path), body).await;
    assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    answer
}

async fn tried(
    cluster: &mut Cluster,
    (at, user): (usize, &str),
    (method, path): (Method, &str),
    body: &Value,
) -> (StatusCode, Value) {
    cluster.auth = Some(secured::login(user));
    let body = Some(body.to_string()).filter(|body| body != "null");
    cluster.call(at, method, path, body.as_deref()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_is_only_there_for_the_user_who_began_it() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;
    let mut ids = Vec::new();
    for user in ["kirk", "admin"] {
        let given = json!({"name": format!("of {user}")});
        let made = done(&mut cluster, (follower, user), (Method::POST, API), &given).await;
        ids.push(made["memory_id"].as_str().expect("an id").to_owned());
    }
    let [of_kirk, of_admin] = <[String; 2]>::try_from(ids).expect("two");
    let messages = format!("{API}/{of_kirk}/messages");
    let said = json!({"input": "Where to?"});
    let said = done(
        &mut cluster,
        (follower, "kirk"),
        (Method::POST, &messages),
        &said,
    )
    .await;
    let message = said["message_id"].as_str().expect("an id").to_owned();
    // Every node shows it to kirk, and only what is kirk's.
    let all = json!({"query": {"match_all": {}}});
    for at in 0..cluster.nodes.len() {
        let kirk = (at, "kirk");
        let list = done(&mut cluster, kirk, (Method::GET, API), &Value::Null).await;
        let list = list["memories"].as_array().expect("a list").clone();
        assert_eq!(list.len(), 1, "{list:?}");
        assert_eq!(list[0]["memory_id"], json!(of_kirk));
        let search = format!("{API}/_search");
        let found = done(&mut cluster, kirk, (Method::POST, &search), &all).await;
        assert_eq!(found["hits"]["total"]["value"], 1);
        assert_eq!(found["hits"]["hits"][0]["_id"], json!(of_kirk));
        let said = done(&mut cluster, kirk, (Method::GET, &messages), &Value::Null).await;
        assert_eq!(said["messages"][0]["input"], "Where to?");
    }
    // Nobody else gets at it, however they ask.
    let change = json!({"name": "mine", "response": "Home"});
    for (method, path, body) in [
        (Method::GET, format!("{API}/{of_kirk}"), Value::Null),
        (Method::PUT, format!("{API}/{of_kirk}"), change.clone()),
        (Method::DELETE, format!("{API}/{of_kirk}"), Value::Null),
        (Method::GET, messages.clone(), Value::Null),
        (Method::POST, messages.clone(), json!({"input": "x"})),
        (
            Method::POST,
            format!("{API}/{of_kirk}/_search"),
            all.clone(),
        ),
        (Method::GET, format!("{API}/message/{message}"), Value::Null),
        (Method::PUT, format!("{API}/message/{message}"), change),
        (
            Method::GET,
            format!("{API}/message/{message}/traces"),
            Value::Null,
        ),
    ] {
        let (status, answer) =
            tried(&mut cluster, (follower, "uhura"), (method, &path), &body).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{path}: {answer}");
        let reason = format!("User [uhura] does not have access to memory {of_kirk}");
        assert_eq!(answer["error"]["reason"], json!(reason));
    }
    // An aggregation could count what others said.
    let count =
        json!({"aggs": {"all": {"global": {}, "aggs": {"n": {"value_count": {"field": "user"}}}}}});
    let search = format!("{API}/_search");
    let (status, answer) = tried(
        &mut cluster,
        (follower, "uhura"),
        (Method::POST, &search),
        &count,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    // A search cannot go on with the conversation of somebody else either.
    for (memory, expected) in [
        (
            &of_admin,
            (
                StatusCode::UNAUTHORIZED,
                format!("User [kirk] does not have access to memory {of_admin}"),
            ),
        ),
        (
            &of_kirk,
            (
                StatusCode::FORBIDDEN,
                "no permissions for [cluster:admin/opensearch/ml/predict]".to_owned(),
            ),
        ),
    ] {
        let asked = json!({
            "search_pipeline": {"response_processors": [{"retrieval_augmented_generation": {
                "model_id": "nope", "context_field_list": ["owner"], "llm_model": "g",
            }}]},
            "ext": {"generative_qa_parameters": {"llm_question": "q", "memory_id": memory}},
        });
        let search = (Method::POST, "/people/_search");
        let (status, answer) = tried(&mut cluster, (follower, "kirk"), search, &asked).await;
        let reason = answer["error"]["reason"].as_str().unwrap_or_default();
        assert_eq!(status, expected.0, "{answer}");
        assert!(reason.starts_with(&expected.1), "{answer}");
    }
}

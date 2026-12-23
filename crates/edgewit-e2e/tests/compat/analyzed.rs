//! What `_analyze` answers, one line for each token.

use serde_json::Value;

use crate::call::ok;

async fn tokens(path: &str, body: &Value) -> Vec<Value> {
    let answer = ok("POST", path, Some(&body.to_string())).await;
    answer["tokens"].as_array().unwrap().clone()
}

fn place(token: &Value) -> String {
    let place = format!(
        "{} {}-{} @{}",
        token["token"].as_str().unwrap(),
        token["start_offset"],
        token["end_offset"],
        token["position"]
    );
    match token.get("positionLength") {
        Some(length) => format!("{place} x{length}"),
        None => place,
    }
}

/// `fox 4-7 @1` for the token `fox` from offset 4 to 7 at position 1, and `new york 0-8 @0 x2` for one that spans two
/// positions.
pub async fn places(path: &str, body: &Value) -> Vec<String> {
    tokens(path, body).await.iter().map(place).collect()
}

/// [`places`], and after each the token's type.
pub async fn places_and_types(path: &str, body: &Value) -> Vec<String> {
    let line = |token: &Value| format!("{} {}", place(token), token["type"].as_str().unwrap());
    tokens(path, body).await.iter().map(line).collect()
}

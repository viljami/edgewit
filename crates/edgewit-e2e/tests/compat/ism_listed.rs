//! The ISM actions `alias`, `allocation`, `notification`, `rollup` and `transform` as OpenSearch 3.10.1 reads, shows
//! and refuses them (ADR 0305). Edgewit's own tests read the same lists.
//! <https://docs.opensearch.org/3.10/im-plugin/ism/policies/#actions>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
    ism::{POLICIES, put_config},
    listed::none,
};

const ACTIONS: &str = include_str!("../../../edgewit-core/src/ism/parse/actions.json");
const TRANSFORMS: &str = include_str!("../../../edgewit/src/ism/transforms.json");

/// What the answer says of an error, without the place in the parser's own buffer.
fn told(error: &Value) -> Value {
    let text = |error: &Value| {
        let reason = error["reason"].as_str().unwrap_or_default();
        json!(reason.split("\n at [Source").next())
    };
    let mut told = json!({"type": error["type"], "reason": text(error)});
    if let Some(cause) = error.get("caused_by") {
        told["cause"] = text(cause);
    }
    if let Some(line) = error.get("line") {
        told["at"] = json!([line, error["col"]]);
    }
    told
}

/// Edgewit reads the job of a transform apart from the policy: `with_places` is false for those.
#[rstest]
#[case::actions(ACTIONS, true)]
#[case::transforms(TRANSFORMS, false)]
#[tokio::test]
async fn an_action_is_read_and_shown_as_listed(#[case] list: &str, #[case] with_places: bool) {
    let list: Vec<(String, Value)> = serde_json::from_str(list).unwrap();
    let mut others = Vec::new();
    for (action, mut expected) in list {
        let path = format!("{POLICIES}/{}", unique_name("ism-listed"));
        // The places are in this text.
        let body = format!(
            "{{\"policy\": {{\"description\": \"x\", \"default_state\": \"s\", \"states\": [{{\"name\": \"s\", \
             \"actions\": [{action}], \"transitions\": []}}]}}}}"
        );
        let (status, answer) = put_config(&path, &body).await;
        let mut found = if status == StatusCode::CREATED {
            let stored = ok("GET", &path, None).await;
            call("DELETE", &path, None).await;
            let mut shown = stored["policy"]["states"][0]["actions"][0].clone();
            shown.as_object_mut().unwrap().remove("retry");
            shown
        } else {
            told(&answer["error"])
        };
        if !with_places {
            for told in [&mut expected, &mut found] {
                let told = told.as_object_mut().unwrap();
                told.remove("at");
                told.remove("cause");
            }
        }
        if found != expected {
            others.push(format!("{action}\n  {expected}\n  {found}"));
        }
    }
    none(&others);
}

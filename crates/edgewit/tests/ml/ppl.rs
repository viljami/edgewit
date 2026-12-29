//! PPL's `kmeans`, `ad` and `ml` (ADR 0484).

use std::fmt::Write as _;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::setup::{App, app};

/// A node with the index `iris`: two groups of flowers, and one flower far from both.
#[fixture]
async fn iris(#[future(awt)] app: App) -> App {
    let mut lines = String::new();
    for n in 0..60_i32 {
        let size = match n {
            59 => 90.0,
            _ if n % 2 == 0 => 1.0 + f64::from(n) / 100.0,
            _ => 9.0 + f64::from(n) / 100.0,
        };
        let document =
            json!({"n": n, "size": size, "kind": if n % 3 == 0 { "wild" } else { "tame" }});
        writeln!(lines, "{{\"index\":{{}}}}\n{document}").expect("text");
    }
    let sent = app.server.post("/iris/_bulk?refresh=true").text(lines);
    sent.content_type("application/json")
        .await
        .assert_status_ok();
    app
}

async fn ask(app: &App, commands: &str) -> (u16, Value) {
    let query = format!("source=iris | sort n | {commands}");
    app.call("POST /_plugins/_ppl", Some(json!({"query": query})))
        .await
}

async fn rows(app: &App, commands: &str) -> Value {
    let (status, answer) = ask(app, commands).await;
    assert_eq!(status, 200, "{commands}: {answer}");
    answer["datarows"].clone()
}

#[rstest]
#[tokio::test]
async fn rows_are_put_in_groups(#[future(awt)] iris: App) {
    let found = rows(
        &iris,
        "where n < 59 | fields size | kmeans centroids=2 | stats count() by ClusterID",
    )
    .await;
    assert_eq!(found, json!([[30, 0], [29, 1]]));
}

#[rstest]
#[case::all("ad", json!([[59]]))]
#[case::each("ad category_field='kind' | where kind = 'tame'", json!([[59]]))]
#[tokio::test]
async fn an_unusual_row_is_found(
    #[future(awt)] iris: App,
    #[case] command: &str,
    #[case] expected: Value,
) {
    let commands = format!("fields size, kind, n | {command} | where size > 50 | fields n");
    let command = commands.replace("size, kind, n | ad |", "size, n | ad |");
    assert_eq!(rows(&iris, &command).await, expected);
}

#[rstest]
#[tokio::test]
async fn a_model_can_be_kept_and_asked(#[future(awt)] iris: App) {
    let trained = rows(
        &iris,
        "fields size | ml action='train' algorithm='kmeans' centroids=2",
    )
    .await;
    assert_eq!(trained[0][0], "COMPLETED", "{trained}");
    let id = trained[0][1].as_str().expect("an id");
    let predict = format!(
        "fields size | head 2 | ml action='predict' algorithm='kmeans' modelid='{id}' | fields size, ClusterID"
    );
    let found = rows(&iris, &predict).await;
    assert_ne!(found[0][1], found[1][1], "{found}");
    assert!(found[0][1].is_number(), "{found}");
    let other = format!("fields size | ml action='predict' algorithm='rcf' modelid='{id}'");
    let (status, answer) = ask(&iris, &other).await;
    assert_eq!(status, 400, "{answer}");
    assert_eq!(
        answer["error"]["details"],
        format!("The model [{id}] does not know the algorithm [BATCH_RCF]")
    );
}

#[rstest]
#[case::argument("kmeans zz=1", "zz")]
#[case::field("ad category_field='nope'", "Field [nope] not found.")]
#[tokio::test]
async fn what_cannot_be_used_is_refused(
    #[future(awt)] iris: App,
    #[case] command: &str,
    #[case] text: &str,
) {
    let (status, answer) = ask(&iris, command).await;
    let details = answer["error"]["details"].as_str().unwrap_or_default();
    assert_eq!(status, 400, "{answer}");
    assert!(details.contains(text), "{answer}");
}

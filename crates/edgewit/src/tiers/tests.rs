use axum::http::StatusCode;
use axum_test::{TestResponse, TestServer};
use edgewit_core::{engine::Engine, settings::remote_store::RemoteStore};
use rstest::{fixture, rstest};
use tempfile::TempDir;

use super::*;
use crate::node::Node;

/// A node on its own with remote-backed `logs`, which has the alias `al`, and `shut`, which is closed.
struct Alone {
    server: TestServer,
    catalog: Arc<Catalog>,
    _dir: TempDir,
}

impl Alone {
    fn new(roles: &[&str]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
        let engine = Arc::new(Engine::new(Arc::clone(&catalog), dir.path(), 15 << 20));
        for name in ["logs", "shut"] {
            let mut meta = IndexMeta::new(name).unwrap();
            meta.closed = name == "shut";
            meta.settings.remote_store = Some(RemoteStore {
                segments: "s".to_owned(),
                translog: "t".to_owned(),
            });
            catalog.create(meta).unwrap();
        }
        let node = Node {
            roles: roles.iter().map(|role| (*role).to_owned()).collect(),
            ..Node::default()
        };
        Self {
            server: TestServer::new(crate::app_with(engine, Arc::new(node))),
            catalog,
            _dir: dir,
        }
    }

    async fn send(&self, method: &str, path: &str) -> TestResponse {
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        self.server.method(method, path).await
    }

    /// Leaves `logs` on its way to the warm nodes since the 7th millisecond.
    fn set_out(&self) {
        let set_out = |meta: &mut IndexMeta| {
            meta.settings.start_moving(true, 7);
            Ok(())
        };
        self.catalog.update(&["logs".to_owned()], set_out).unwrap();
    }

    fn state(&self) -> &'static str {
        self.catalog.get("logs").unwrap().settings.tier().name()
    }
}

#[fixture]
fn hot() -> Alone {
    Alone::new(&["cluster_manager", "data"])
}

#[fixture]
fn warm_too() -> Alone {
    Alone::new(&["cluster_manager", "data", "warm"])
}

/// As OpenSearch 3.10.1 refuses them.
#[rstest]
#[case::two_to_warm(
    "POST",
    "/a,b/_tier/warm",
    "hot to warm tiering request should contain exactly one index"
)]
#[case::two_to_hot(
    "POST",
    "/a,b/_tier/hot",
    "warm to hot tiering request should contain exactly one index"
)]
#[case::two_cancelled(
    "POST",
    "/_tier/_cancel/a,b",
    "Cancel tiering request should contain exactly one index"
)]
#[case::two_shown("GET", "/a,b/_tier", "request should contain single index")]
#[case::system("POST", "/.tasks/_tier/warm", "Index is blocklisted for migrations")]
#[case::system_cancelled("POST", "/_tier/_cancel/.tasks", "Index is blocklisted for migrations")]
#[case::stream(
    "POST",
    "/.ds-s-000001/_tier/warm",
    "Failed to resolve index: .ds-s-000001"
)]
#[case::missing("POST", "/nope/_tier/warm", "Failed to resolve index: nope")]
#[case::missing_shown("GET", "/nope/_tier", "Failed to resolve index: nope")]
#[case::pattern("POST", "/log*/_tier/hot", "Failed to resolve index: log*")]
#[case::all_shown("GET", "/_all/_tier", "Failed to resolve index: _all")]
#[case::closed("GET", "/shut/_tier", "Failed to resolve index: shut")]
#[case::still("GET", "/logs/_tier", "Index [logs] has no active migrations")]
#[case::not_cancelled(
    "POST",
    "/_tier/_cancel/logs",
    "Index [logs] is not currently undergoing tiering operation"
)]
#[case::missing_cancelled(
    "POST",
    "/_tier/_cancel/nope",
    "Index [nope] is not currently undergoing tiering operation"
)]
#[case::no_warm_node(
    "POST",
    "/logs/_tier/warm",
    "Rejecting tiering request for index [logs] because there are no nodes found with the warm role"
)]
#[case::parameter(
    "POST",
    "/logs/_tier/warm?bogus=1",
    "request [/logs/_tier/warm] contains unrecognized parameter: [bogus]"
)]
#[case::parameter_of_cancel(
    "POST",
    "/_tier/_cancel/logs?bogus=1",
    "request [/_tier/_cancel/logs] contains unrecognized parameter: [bogus]"
)]
#[case::parameter_of_status(
    "GET",
    "/logs/_tier?bogus=1",
    "request [/logs/_tier] contains unrecognized parameter: [bogus]"
)]
#[case::parameter_of_all(
    "GET",
    "/_tier/all?bogus=1",
    "request [/_tier/all] contains unrecognized parameter: [bogus]"
)]
#[case::no_tier(
    "GET",
    "/_tier/all?target=warm",
    "Invalid format. Target Tier must be in the form '_tier'"
)]
#[case::other_tier(
    "GET",
    "/_tier/all?target=_cold",
    "Invalid target tier. Target Tier must be either '_hot' or '_warm'"
)]
#[tokio::test]
async fn what_cannot_be_is_refused(
    hot: Alone,
    #[case] method: &str,
    #[case] path: &str,
    #[case] reason: &str,
) {
    let answer = hot.send(method, path).await;
    assert_eq!(answer.status_code(), StatusCode::BAD_REQUEST);
    let error = &answer.json::<Value>()["error"];
    assert_eq!(error["type"], "illegal_argument_exception");
    assert_eq!(error["reason"], reason);
}

#[rstest]
#[case::missing("nope", "index_not_found_exception", "no such index [nope]")]
#[case::closed("shut", "index_closed_exception", "closed")]
#[tokio::test]
async fn an_index_that_is_not_there_is_the_cause(
    hot: Alone,
    #[case] name: &str,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let answer = hot.send("GET", &format!("/{name}/_tier")).await;
    let cause = &answer.json::<Value>()["error"]["caused_by"];
    assert_eq!(
        (&cause["type"], &cause["reason"]),
        (&json!(kind), &json!(reason))
    );
}

#[rstest]
#[tokio::test]
async fn a_node_that_is_hot_and_warm_has_nothing_to_move(warm_too: Alone) {
    for (tier, then) in [("warm", "WARM"), ("hot", "HOT")] {
        let answer = warm_too.send("POST", &format!("/logs/_tier/{tier}")).await;
        assert_eq!(answer.json::<Value>(), json!({"acknowledged": true}));
        assert_eq!(warm_too.state(), then);
    }
}

/// Only an index that is already on its way there is left to go on.
#[rstest]
#[case::there_already(true, "warm", "WARM", "HOT")]
#[case::on_its_way_there(false, "hot", "HOT_TO_WARM", "WARM")]
#[tokio::test]
async fn an_index_moves_only_from_the_other_tier(
    warm_too: Alone,
    #[case] has_arrived: bool,
    #[case] to: &str,
    #[case] is: &str,
    #[case] must_be: &str,
) {
    if has_arrived {
        warm_too.send("POST", "/logs/_tier/warm").await;
    } else {
        warm_too.set_out();
    }
    let answer = warm_too.send("POST", &format!("/logs/_tier/{to}")).await;
    assert_eq!(answer.status_code(), StatusCode::BAD_REQUEST);
    let to = to.to_uppercase();
    assert_eq!(
        answer.json::<Value>()["error"]["reason"],
        format!(
            "Cannot migrate index [logs] to {to} tier: index is currently in [{is}] tier. Index must be in {must_be} \
             tier to perform this migration."
        )
    );
}

#[rstest]
#[tokio::test]
async fn a_move_shows_until_it_is_cancelled(hot: Alone) {
    hot.set_out();
    let shown = json!({"tiering_status": {
        "index": "logs",
        "state": "RUNNING_SHARD_RELOCATION",
        "source": "HOT",
        "target": "WARM",
        "start_time": 7,
        "shard_level_status": {"running": 0, "total": 2, "pending": 2, "succeeded": 0},
    }});
    let status = hot.send("GET", "/logs/_tier?detailed=true").await;
    assert_eq!(status.json::<Value>(), shown);
    // Asked for again, it goes on.
    let again = hot.send("POST", "/logs/_tier/warm").await;
    assert_eq!(again.json::<Value>(), json!({"acknowledged": true}));
    assert_eq!(hot.send("GET", "/logs/_tier").await.json::<Value>(), shown);

    let cancelled = hot.send("POST", "/_tier/_cancel/logs").await;
    assert_eq!(cancelled.json::<Value>(), json!({"acknowledged": true}));
    assert_eq!(hot.state(), "HOT");
    let status = hot.send("GET", "/logs/_tier").await;
    assert_eq!(status.status_code(), StatusCode::BAD_REQUEST);
}

#[rstest]
#[case::text("", "logs RUNNING_SHARD_RELOCATION HOT WARM\n")]
#[case::header("?v=true&h=idx,target", "idx  target\nlogs WARM\n")]
#[case::to_warm("?target=_warm&h=index", "logs\n")]
#[case::to_hot("?target=_hot", "")]
#[case::json("?format=json&h=index,source", r#"[{"index":"logs","source":"HOT"}]"#)]
#[case::help(
    "?help=true",
    "index  | i,idx | index name                         \n\
     state  |       |  the current state of the migration\n\
     source |       |  source tier                       \n\
     target |       |  destination tier                  \n"
)]
#[tokio::test]
async fn every_move_is_listed(hot: Alone, #[case] query: &str, #[case] rows: &str) {
    assert_eq!(hot.send("GET", "/_tier/all").await.text(), "");
    hot.set_out();
    let listed = hot.send("GET", &format!("/_tier/all{query}")).await;
    assert_eq!(listed.text(), rows);
}

#[test]
fn a_detailed_status_names_the_nodes_that_shards_go_to() {
    use edgewit_cluster::{Command, Member, Metadata, state::IndexShards};

    let mut meta = IndexMeta::new("logs").unwrap();
    let mut state = ClusterState::default();
    for (id, role) in [("d", "data"), ("w", "warm")] {
        let member = Member {
            id: id.to_owned(),
            roles: vec![role.to_owned()],
            version: env!("CARGO_PKG_VERSION").to_owned(),
            ..Member::default()
        };
        state.apply(&Command::Join(member), 1);
    }
    for (to_warm, at) in [(false, 2), (true, 3)] {
        meta.settings.start_moving(to_warm, 7);
        let index = IndexShards {
            shards: 1,
            tier: of(&meta.settings),
            ..IndexShards::default()
        };
        let metadata = Metadata {
            indices: [(meta.uuid.clone(), index)].into(),
            ..Metadata::default()
        };
        state.apply(&Command::Metadata(metadata), at);
    }
    let shards =
        |detailed| described(&meta, &state, detailed).unwrap()["shard_level_status"].clone();
    let counted = json!({"running": 1, "total": 1, "pending": 0, "succeeded": 0});
    assert_eq!(shards(false), counted);
    let to = json!([{"source_shard_id": 0, "relocating_node_id": "w"}]);
    assert_eq!(shards(true)["shard_relocation_status"], to);
}

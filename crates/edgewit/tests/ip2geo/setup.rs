//! A node with the job that reads databases, and a server that has some.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Router,
    extract::Path,
    http::{Method, StatusCode},
    response::{IntoResponse as _, Redirect, Response},
    routing::get,
};
use axum_test::TestServer;
use edgewit::{detectors, forward::run::Source, ip2geo::job, node::Node};
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::fixture;
use serde_json::{Value, json};
use tempfile::TempDir;

pub const API: &str = "/_plugins/geospatial/ip2geo/datasource";
pub const DENIED: &str = "plugins.geospatial.ip2geo.datasource.endpoint.denylist";

const INDEX: &str = "/.scheduler-geospatial-ip2geo-datasource";

/// How long the job may take to do something.
const PATIENCE: Duration = Duration::from_secs(30);

const DATABASE: &str = r#""network","country_iso_code","city_name"
"1.1.1.0/24","AU","Brisbane"
"8.8.8.0/24","US",""
"2001:4860::/32","US","Mountain ""View"""
"#;

/// An archive with `content` as `geo.csv`, or as `other.csv`, which nobody looks for.
fn archive(name: &str, content: &str) -> Vec<u8> {
    let mut archive = b"PK\x03\x04".to_vec();
    archive.extend([0; 14]);
    let size = u32::try_from(content.len()).expect("a small file");
    archive.extend([size.to_le_bytes(), size.to_le_bytes()].concat());
    archive.extend([u8::try_from(name.len()).expect("a short name"), 0, 0, 0]);
    archive.extend([name.as_bytes(), content.as_bytes(), b"PK\x01\x02"].concat());
    archive
}

/// `<name>.json` is a manifest and `<name>.zip` its database.
fn file(host: &str, file: &str) -> Response {
    let (name, kind) = file.split_once('.').unwrap_or_default();
    let missing = StatusCode::NOT_FOUND.into_response();
    if kind == "json" {
        let mut manifest = json!({
            "url": format!("http://{host}/{name}.zip"), "db_name": "geo.csv", "sha256_hash": name,
            "valid_for_in_days": 30, "updated_at_in_epoch_milli": 1_700_000_000_000_i64, "provider": "test",
        });
        match name {
            "missing" => return missing,
            "moved" => return Redirect::temporary("/m.json").into_response(),
            "short" => manifest["valid_for_in_days"] = json!(2),
            "nourl" => manifest["url"] = Value::Null,
            "badurl" => manifest["url"] = json!("nope"),
            // The link is denied always.
            "inside" => manifest["url"] = json!("http://169.254.169.254/m.zip"),
            _ => {}
        }
        return manifest.to_string().into_response();
    }
    let content = match name {
        "m" | "short" => DATABASE.to_owned(),
        "m2" => DATABASE.replace("Brisbane", "Sydney"),
        "less" => "network,country_iso_code\n1.1.1.0/24,AU\n".to_owned(),
        "one" => "network\n1.1.1.0/24\n".to_owned(),
        "uneven" => "network,a\n1.1.1.0/24,x,y\n".to_owned(),
        "badip" => "network,a\nnope,x\n".to_owned(),
        "other" => return archive("other.csv", DATABASE).into_response(),
        _ => return missing,
    };
    archive("geo.csv", &content).into_response()
}

pub struct App {
    server: TestServer,
    host: String,
    _data: TempDir,
}

/// A node that may ask this machine.
#[fixture]
pub async fn app() -> App {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let host = listener.local_addr().expect("an address").to_string();
    let named = host.clone();
    let files = move |Path(name): Path<String>| {
        let found = file(&named, &name);
        async move { found }
    };
    let files = Router::new().route("/{name}", get(files));
    tokio::spawn(async move { axum::serve(listener, files).await });

    let data = tempfile::tempdir().expect("a directory");
    let catalog = Catalog::open(data.path()).expect("a catalog");
    let engine = Arc::new(Engine::new(Arc::new(catalog), data.path(), 15 << 20));
    engine.recover().expect("an empty directory");
    let node = Arc::new(Node {
        data_dir: data.path().to_owned(),
        ..Node::default()
    });
    let api = edgewit::app_with(Arc::clone(&engine), Arc::clone(&node));
    let source = Source {
        engine,
        node,
        cluster: None,
    };
    job::start(source.clone());
    detectors::job::start(source, api.clone());
    let app = App {
        server: TestServer::new(api),
        host,
        _data: data,
    };
    app.ok(
        "PUT /_cluster/settings",
        json!({"persistent": {DENIED: ["192.0.2.0/24"]}}),
    )
    .await;
    app
}

impl App {
    /// Where the manifest `name` is.
    pub fn address(&self, name: &str) -> String {
        format!("http://{}/{name}.json", self.host)
    }

    async fn call(&self, request: &str, body: Value) -> (StatusCode, Value) {
        let (method, path) = request.split_once(' ').expect("a method and a path");
        let method = Method::from_bytes(method.as_bytes()).expect("a method");
        let request = self.server.method(method, path);
        let answer = match body {
            Value::Null => request.await,
            Value::String(lines) => {
                request
                    .text(lines)
                    .content_type("application/x-ndjson")
                    .await
            }
            body => request.json(&body).await,
        };
        (
            answer.status_code(),
            serde_json::from_str(&answer.text()).unwrap_or_default(),
        )
    }

    pub async fn ok(&self, request: &str, body: Value) -> Value {
        let (status, answer) = self.call(request, body).await;
        assert!(status.is_success(), "{request}: {status} {answer}");
        answer
    }

    /// The status and the reason of a request that fails.
    pub async fn refused(&self, request: &str, body: Value) -> (StatusCode, String) {
        let (status, answer) = self.call(request, body).await;
        let reason = answer["error"]["reason"].as_str();
        (status, reason.unwrap_or_default().to_owned())
    }

    /// Makes the datasource `name` of the manifest `file`.
    pub async fn create(&self, name: &str, file: &str) {
        let body = json!({"endpoint": self.address(file)});
        let made = self.ok(&format!("PUT {API}/{name}"), body).await;
        assert_eq!(made, json!({"acknowledged": true}));
    }

    /// Makes the pipeline `t`, which uses the datasource `name`.
    pub async fn pipeline(&self, name: &str) {
        let body = json!({"processors": [{"ip2geo": {"field": "ip", "datasource": name}}]});
        self.ok("PUT /_ingest/pipeline/t", body).await;
    }

    pub async fn shown(&self, name: &str) -> Value {
        self.ok(&format!("GET {API}/{name}"), Value::Null).await["datasources"][0].take()
    }

    /// The datasource `t` once `done` says so.
    pub async fn until(&self, done: impl Fn(&Value) -> bool) -> Value {
        let begun = Instant::now();
        loop {
            let kept = self.shown("t").await;
            if done(&kept) {
                return kept;
            }
            assert!(begun.elapsed() < PATIENCE, "{kept}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The datasource `name` once the job is done with it.
    pub async fn settled(&self, name: &str) -> Value {
        assert_eq!(name, "t");
        self.until(|kept| kept["state"] != "CREATING").await
    }

    /// Has the datasource `name` read ten days ago.
    pub async fn make_due(&self, name: &str) {
        let path = format!("{INDEX}/_doc/{name}");
        let mut kept = self.ok(&format!("GET {path}"), Value::Null).await["_source"].take();
        for time in [
            "/system_schedule/interval/start_time",
            "/update_stats/last_succeeded_at_in_epoch_millis",
        ] {
            let time = kept.pointer_mut(time).expect("a time");
            *time = json!(time.as_i64().expect("a number") - 10 * 24 * 60 * 60 * 1000);
        }
        self.ok(&format!("PUT {path}?refresh=true"), kept).await;
    }

    /// How many databases there are.
    pub async fn databases(&self) -> usize {
        let path = "GET /_cat/indices/.geospatial-ip2geo-data*?format=json&expand_wildcards=all";
        let found = self.ok(path, Value::Null).await;
        found.as_array().map_or(0, Vec::len)
    }
}

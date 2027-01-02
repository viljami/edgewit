//! A node with security, a few users, and the settings of these tests.

use std::{
    fmt::Write as _,
    fs::File,
    net::SocketAddr,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_cluster::client::Client;
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::process::{Child, Command};

/// The password of every user here, and its bcrypt hash with 4 rounds, so that tests stay fast.
pub const PASSWORD: &str = "test-password";
const HASH: &str = "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS";

/// The users and their roles.
const USERS: &[(&str, &[&str])] = &[
    ("admin", &["all_access"]),
    // Sees some of `people`.
    ("ann", &["red"]),
    // So does its first role; its second says nothing of hiding.
    ("bob", &["red", "plain"]),
    ("wor1", &["worker"]),
    ("kim", &["worker", "keeper"]),
    ("boss", &["worker"]),
    // They use the REST API, but for what is switched off.
    ("hal", &["half"]),
    ("quin", &["quarter"]),
    ("hope", &["half", "quarter"]),
    ("allan", &["all_access", "quarter"]),
    ("rita", &["quarter", "by_permission"]),
];

const ROLES: &str = r#"
red:
  cluster_permissions: ["*"]
  index_permissions:
    - index_patterns: ["people"]
      dls: '{"term":{"team":"red"}}'
      fls: ["~pay"]
      masked_fields: ["name"]
      allowed_actions: ["*"]
    - index_patterns: ["copy"]
      allowed_actions: ["*"]
plain:
  index_permissions:
    - index_patterns: ["peo*"]
      allowed_actions: ["indices:monitor/*"]
worker:
  cluster_permissions: ["*"]
  index_permissions:
    - index_patterns: ["*"]
      allowed_actions: ["*"]
keeper:
  cluster_permissions: ["cluster_monitor"]
half: {}
quarter: {}
by_permission:
  cluster_permissions: ["restapi:admin/roles", "restapi:admin/tenants"]
"#;

const AUDIT: &str =
    "config:\n  enabled: true\n  audit:\n    enable_rest: true\n    disabled_rest_categories: []\n";

/// Under OpenSearch's names, as its Docker image takes them.
const SETTINGS: &[(&str, &str)] = &[
    ("plugins.security.compliance.immutable_indices", "frozen*"),
    ("plugins.security.protected_indices.enabled", "true"),
    ("plugins.security.protected_indices.indices", "guard*"),
    ("plugins.security.protected_indices.roles", "keeper"),
    (
        "plugins.security.authcz.rest_impersonation_user.boss",
        "ann, wor*, ghost",
    ),
    (
        "plugins.security.restapi.password_validation_regex",
        "(?=.*[A-Z])(?=.*[0-9]).{8,}",
    ),
    (
        "plugins.security.restapi.password_validation_error_message",
        "Use 8 characters, a digit and a capital.",
    ),
    (
        "plugins.security.restapi.roles_enabled",
        "all_access, half, quarter",
    ),
    (
        "plugins.security.restapi.endpoints_disabled.half.ROLES",
        "PUT, DELETE",
    ),
    (
        "plugins.security.restapi.endpoints_disabled.half.ROLESMAPPING",
        "GET",
    ),
    (
        "plugins.security.restapi.endpoints_disabled.quarter.ROLES",
        "put, GET",
    ),
    (
        "plugins.security.restapi.endpoints_disabled.quarter.internalusers",
        "*",
    ),
    (
        "plugins.security.restapi.endpoints_disabled.global.TENANTS",
        "DELETE, PATCH",
    ),
    (
        "plugins.security.restapi.endpoints_disabled.global.ACCOUNT",
        "PUT",
    ),
    ("plugins.security.audit.type", "debug"),
];

pub struct Node {
    addr: SocketAddr,
    child: Child,
    client: Client,
    pub dir: TempDir,
}

/// A command that runs a node in `dir` with security and [`SETTINGS`].
pub fn command(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_edgewit"));
    command
        .env_clear()
        .env("EDGEWIT_DATA_DIR", dir.join("data"))
        .env("EDGEWIT_SECURITY__ENABLED", "true")
        .env("EDGEWIT_SECURITY__CONFIG_DIR", dir.join("security"))
        .env("path.repo", dir.join("backups"))
        .envs(SETTINGS.iter().copied())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}

impl Node {
    pub async fn start() -> Self {
        let dir = tempfile::tempdir().expect("a directory");
        let config = dir.path().join("security");
        std::fs::create_dir(&config).expect("the security configuration's directory");
        let mut users = String::new();

        for (name, roles) in USERS {
            let _ = write!(
                users,
                "{name}:\n  hash: \"{HASH}\"\n  opendistro_security_roles: {roles:?}\n"
            );
        }
        let mapping = "all_access:\n  users: [\"admin\"]\n";
        for (kind, file, body) in [
            ("internalusers", "internal_users.yml", users.as_str()),
            ("roles", "roles.yml", ROLES),
            ("rolesmapping", "roles_mapping.yml", mapping),
            ("audit", "audit.yml", AUDIT),
        ] {
            let text = format!("_meta:\n  type: {kind}\n  config_version: 2\n{body}");
            std::fs::write(config.join(file), text).expect("a file of the configuration");
        }
        Self::start_in(dir).await
    }

    /// The same node again, after a stop.
    pub async fn restart(self) -> Self {
        let Self { dir, mut child, .. } = self;
        child.kill().await.expect("the node stops");
        Self::start_in(dir).await
    }

    async fn start_in(dir: TempDir) -> Self {
        // Another process may take the port before the node does.
        for _ in 0..5 {
            let addr = SocketAddr::from(([127, 0, 0, 1], edgewit_testkit_ports::free_port()));
            let log = File::create(dir.path().join("out")).expect("a file for its output");
            let mut child = command(dir.path())
                .env("EDGEWIT_BIND", addr.to_string())
                .stdout(log)
                .spawn()
                .expect("spawn edgewit");
            let client = Client::new(None);
            let started = Instant::now();
            while child.try_wait().expect("the node's status").is_none() {
                assert!(started.elapsed() < Duration::from_secs(30), "never started");
                let asked = send(&client, addr, "admin", "POST /_refresh", "", None).await;
                if matches!(asked, Ok((200, _))) {
                    return Self {
                        addr,
                        child,
                        client,
                        dir,
                    };
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
        panic!("the node ended at every start");
    }

    /// What `user` is answered to `line`, a method and a path.
    pub async fn call(&self, user: &str, line: &str, body: &Value) -> (u16, Value) {
        self.call_as(user, None, line, body).await
    }

    /// The same, acting as `other`.
    pub async fn call_as(
        &self,
        user: &str,
        other: Option<&str>,
        line: &str,
        body: &Value,
    ) -> (u16, Value) {
        let body = match body {
            Value::Null => String::new(),
            Value::String(lines) => lines.clone(),
            body => body.to_string(),
        };
        let sent = send(&self.client, self.addr, user, line, &body, other).await;
        sent.expect("an answer")
    }

    /// The answer to a request that works.
    pub async fn ok(&self, user: &str, line: &str, body: &Value) -> Value {
        let (status, answer) = self.call(user, line, body).await;
        assert!(matches!(status, 200 | 201), "{user} {line}: {answer}");
        answer
    }

    /// The status and the reason of a request that is refused, or only the status of one that works.
    pub async fn said(&self, user: &str, line: &str, body: &Value) -> String {
        let (status, answer) = self.call(user, line, body).await;
        let error = &answer["error"];
        match (&error["type"], &error["reason"], &answer["reason"]) {
            (Value::String(kind), reason, _) => {
                format!("{status} {kind}: {}", reason.as_str().unwrap_or_default())
            }
            (_, Value::String(reason), _) | (_, _, Value::String(reason)) => {
                format!("{status} {reason}")
            }
            _ => status.to_string(),
        }
    }

    /// `GET /{index}/_search` of `user`: the documents, by id.
    pub async fn found(&self, user: &str, index: &str) -> Vec<Value> {
        let answer = self
            .ok(
                user,
                &format!("GET /{index}/_search?sort=_id"),
                &Value::Null,
            )
            .await;
        let hits = answer["hits"]["hits"].as_array().expect("hits");
        hits.iter().map(|hit| hit["_source"].clone()).collect()
    }

    /// Changes cluster settings as the admin.
    pub async fn set(&self, name: &str, value: &Value) {
        let body = json!({"persistent": {name: value}});
        self.ok("admin", "PUT /_cluster/settings", &body).await;
    }

    /// Makes `people`, whose members of the team `red` are 0 and 2.
    pub async fn with_people(self) -> Self {
        for (id, (name, team)) in [("ada", "red"), ("bo", "blue"), ("cy", "red")]
            .iter()
            .enumerate()
        {
            let person = json!({"name": name, "team": team, "pay": id});
            self.ok(
                "admin",
                &format!("PUT /people/_doc/{id}?refresh=true"),
                &person,
            )
            .await;
        }
        self
    }
}

async fn send(
    client: &Client,
    addr: SocketAddr,
    user: &str,
    line: &str,
    body: &str,
    acting_as: Option<&str>,
) -> Result<(u16, Value), String> {
    let (method, path) = line.split_once(' ').expect("a method and a path");
    let mut headers = HeaderMap::new();
    let kind = HeaderValue::from_static("application/x-ndjson");
    headers.insert(header::CONTENT_TYPE, kind);
    let login = format!("Basic {}", STANDARD.encode(format!("{user}:{PASSWORD}")));
    headers.insert(header::AUTHORIZATION, login.parse().expect("a header"));
    if let Some(other) = acting_as {
        let name = HeaderName::from_static("opendistro_security_impersonate_as");
        headers.insert(name, other.parse().expect("a header"));
    }
    let method: Method = method.parse().expect("a method");
    let limit = Duration::from_secs(60);
    let reply = client
        .send(
            &addr.to_string(),
            method,
            path,
            &headers,
            body.to_owned().into(),
            limit,
        )
        .await
        .map_err(|err| err.message)?;
    let status: StatusCode = reply.status;
    Ok((
        status.as_u16(),
        serde_json::from_slice(&reply.body).unwrap_or(Value::Null),
    ))
}

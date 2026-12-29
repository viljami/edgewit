//! What a cluster metrics monitor asks its own cluster and others (ADR 0464). Another cluster answers over the transport
//! (ADR 0085), with the permissions that it gives the monitor's user.

use std::{sync::Arc, time::Duration};

use axum::{
    Json,
    body::Bytes,
    extract::State,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_alerting::{
    limits,
    metrics::{self, Metrics},
};
use edgewit_security::user::User;
use futures_util::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::run::Run;
use crate::{
    cluster::{
        Cluster,
        ccs::{self, RemoteUser},
        route::Context,
    },
    internal::{Failed, as_user, send_with},
    remote::configured,
};

/// The transport path that another cluster serves.
pub const PATH: &str = "/_cluster_internal/remote_metrics";

/// How long another cluster may take. A run has a limit of its own.
const TIMEOUT: Duration = Duration::from_secs(60);

/// What another cluster is asked for.
#[derive(Debug, Serialize, Deserialize)]
pub struct Ask {
    path: String,
    user: Option<RemoteUser>,
}

/// What it answers.
#[derive(Debug, Serialize, Deserialize)]
pub enum Answer {
    Found(Value),
    Failed { status: u16, reason: String },
}

impl Run<'_> {
    /// What the monitor sees of the API that it looks at: the answer of its own cluster, or one for each that it names.
    pub(super) async fn look_at(&self, metrics: &Metrics) -> Result<Value, Failed> {
        let path = metrics.request().map_err(Failed::without_answer)?;
        if metrics.clusters.is_empty() || !limits::get().clusters {
            return seen(metrics, self.ask(Method::GET, &path, None).await);
        }
        let names = metrics.clusters.iter();
        let asked: Vec<_> = names.map(|name| self.look_in(name, &path)).collect();
        let mut all = Map::new();
        for (name, found) in metrics.clusters.iter().zip(join_all(asked).await) {
            all.insert(name.clone(), seen(metrics, found)?);
        }
        Ok(Value::Object(all))
    }

    /// What is at `path` in the cluster `name`.
    async fn look_in(&self, name: &str, path: &str) -> Result<Value, Failed> {
        if name == self.on.node.cluster_name {
            return self.ask(Method::GET, path, None).await;
        }
        ask(self.on.cluster, name, path, self.on.user).await
    }
}

/// What triggers see of what was `found`.
fn seen(metrics: &Metrics, found: Result<Value, Failed>) -> Result<Value, Failed> {
    match found {
        Ok(answer) => Ok(metrics.result(answer)),
        Err(failed) if failed.status == 404 && metrics.may_be_missing() => {
            Ok(metrics.result(json!([])))
        }
        Err(failed) => Err(failed),
    }
}

/// Asks the cluster `name` for what is at `path`, as `user`.
pub(super) async fn ask(
    cluster: Option<&Cluster>,
    name: &str,
    path: &str,
    user: Option<&User>,
) -> Result<Value, Failed> {
    let remotes = cluster.map(|cluster| configured(&cluster.settings.flat()));
    let remote = remotes.and_then(|mut remotes| remotes.remove(name));
    let (Some(cluster), Some(remote)) = (cluster, remote) else {
        return Err(Failed::without_answer(format!(
            "no such remote cluster: [{name}]"
        )));
    };
    let ask = Ask {
        path: path.to_owned(),
        user: user.map(RemoteUser::of),
    };
    let body = serde_json::to_vec(&ask).map_err(Failed::without_answer)?;
    let sent = ccs::send(cluster, &remote, PATH, body, TIMEOUT).await;
    let reply = sent
        .map_err(|_| Failed::without_answer(format!("unable to reach remote cluster [{name}]")))?;
    match serde_json::from_slice(&reply.body).map_err(Failed::without_answer)? {
        Answer::Found(value) => Ok(value),
        Answer::Failed { status, reason } => Err(Failed { status, reason }),
    }
}

/// The transport endpoint: what this cluster answers a monitor of another one.
pub async fn endpoint(State(context): State<Arc<Context>>, body: Bytes) -> Response {
    let Ok(ask) = serde_json::from_slice::<Ask>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let answer = match answered(&context, ask).await {
        Ok(value) => Answer::Found(value),
        Err(Failed { status, reason }) => Answer::Failed { status, reason },
    };
    Json(answer).into_response()
}

async fn answered(context: &Context, ask: Ask) -> Result<Value, Failed> {
    if !metrics::is_asked(&ask.path) {
        return Err(Failed {
            status: 400,
            reason: format!("[{}] is nothing that monitors look at", ask.path),
        });
    }
    let user = ask.user.map(|user| User {
        name: user.name,
        backend_roles: user.backend_roles,
        attributes: std::collections::BTreeMap::new(),
        security_roles: Vec::new(),
    });
    let api = context.node.api.get()?;
    let (api, extensions) = as_user(&context.node, &api, user.as_ref(), "monitor")?;
    send_with(api, Method::GET, &ask.path, None, extensions).await
}

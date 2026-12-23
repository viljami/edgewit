//! Failed logins in a cluster (ADR 0170): each node tells the others about the ones it counts, so a client gets the same number of
//! guesses whether it asks one node or all of them, and a client blocked on one node is blocked on every node.

use std::{net::IpAddr, sync::Arc, time::Duration};

use axum::{Json, extract::State};

use super::route::Context;
use crate::security::sign_in::count_failure;

/// The transport endpoint that takes the address of a client that failed to sign in.
pub const PATH: &str = "/_cluster_internal/failed_login";

/// How long another node may take to answer. A notice that is lost is not sent again: this node has the full count.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Counts a failed login another node saw.
pub async fn endpoint(State(context): State<Arc<Context>>, Json(client): Json<IpAddr>) -> Json<()> {
    if let Some(layer) = context.cluster.security.get() {
        count_failure(&layer.lockout, client);
    }
    Json(())
}

/// Tells every other live node, in the background, that `client` failed to sign in here.
pub fn tell(context: &Arc<Context>, client: IpAddr) {
    let context = Arc::clone(context);
    tokio::spawn(async move {
        let cluster = &context.cluster;
        let state = cluster.state();
        let told = state
            .live_members()
            .filter(|member| member.id != cluster.local.id)
            .map(async |member| {
                let answer =
                    cluster
                        .client
                        .post_json::<_, ()>(&member.transport, PATH, &client, TIMEOUT);
                if let Err(err) = answer.await {
                    tracing::debug!(
                        "node [{}] was not told of a failed login: {err}",
                        member.name
                    );
                }
            });
        futures_util::future::join_all(told).await;
    });
}

//! Starting a follower index (ADR 0087): what `_start` and the auto-follow rules (ADR 0089) both do. The leader's
//! metadata is read, the follower is created with its shards and mappings, and `replication.json` gets the follower,
//! bootstrapping. The caller holds the metadata lock and publishes afterwards.

use std::{path::Path, sync::Arc};

use axum::response::Response;
use edgewit_core::{
    catalog::IndexMeta, create_body::raise_limits, engine::Engine, error::IndexError,
};
use serde_json::json;

use super::{
    leader,
    store::{self, Follower, Status, USER_INITIATED},
};
use crate::{
    cluster::{Cluster, ccs::RemoteUser},
    error::OpenSearchError,
    indices::blocking,
    remote::Remote,
};

/// A follower to start.
#[derive(Debug, Clone)]
pub struct Start {
    /// The follower index to create.
    pub index: String,
    pub leader_index: String,
    /// The user who starts it, whom the leader checks.
    pub user: Option<RemoteUser>,
}

/// Makes `start.index` a follower of `start.leader_index` on `remote`.
///
/// # Errors
///
/// 400 for a bad follower name, a follower index that exists or a replicated leader; 404 for a missing leader index;
/// the leader's 403; 500 for a leader that does not answer.
pub async fn begin(
    cluster: &Cluster,
    engine: &Arc<Engine>,
    dir: &Path,
    remote: &Remote,
    start: Start,
) -> Result<(), Response> {
    let Start {
        index,
        leader_index,
        user,
    } = start;
    edgewit_core::name::validate(&index).map_err(OpenSearchError::from)?;
    let ask = leader::Ask {
        index: leader_index.clone(),
        since: None,
        size: 0,
        user: user.clone(),
    };
    let leader = match leader::ask(cluster, remote, leader::INDEX, &ask).await {
        Ok(leader::Answer::Index(text)) => serde_json::from_str::<IndexMeta>(&text)
            .map_err(|err| OpenSearchError::from(IndexError::from(std::io::Error::other(err))))?,
        Ok(_) => return Err(leader::failed(500, "the leader answered something else")),
        Err(response) if response.status().as_u16() == 404 => {
            return Err(OpenSearchError::from(IndexError::not_found(&format!(
                "{}:{leader_index}",
                remote.alias
            )))
            .into());
        }
        Err(response) => return Err(response),
    };
    if leader.settings.follower_of.is_some() {
        return Err(OpenSearchError::illegal_argument(format!(
            "Cannot Replicate a Replicated Index {leader_index}"
        ))
        .into());
    }
    let (engine, dir, alias) = (Arc::clone(engine), dir.to_path_buf(), remote.alias.clone());
    blocking(move || {
        if engine.catalog().contains(&index) {
            return Err(IndexError::illegal_argument(format!(
                "Cant use same index again for replication. Delete the index:{index}"
            )));
        }
        let mut meta = engine.new_index(&index, &follower_body(&leader)?)?;
        meta.settings.follower_of = Some(leader.name.clone());
        engine.create_index(&meta)?;
        let mut followers = store::load(&dir)?;
        let generation = followers.get(&index).map_or(0, |old| old.generation) + 1;
        followers.insert(
            index,
            Follower {
                leader_alias: alias,
                leader_index,
                status: Status::Bootstrapping,
                reason: USER_INITIATED.to_owned(),
                cursor: None,
                leader_visible: 0,
                user,
                generation,
            },
        );
        Ok(store::save(&dir, &followers)?)
    })
    .await?;
    Ok(())
}

/// The create body of a follower of `leader`: its shards, replicas, refresh interval and mappings.
fn follower_body(leader: &IndexMeta) -> Result<Vec<u8>, IndexError> {
    let mut settings = json!({
        "index.number_of_shards": leader.settings.number_of_shards,
        "index.number_of_replicas": leader.settings.number_of_replicas,
    });
    if let Some(interval) = &leader.settings.refresh_interval {
        settings["index.refresh_interval"] = json!(interval);
    }
    let mappings = edgewit_core::render::index(leader)["mappings"].clone();
    let mut body = json!({"settings": settings, "mappings": mappings});
    raise_limits(&mut body)?;
    Ok(body.to_string().into_bytes())
}

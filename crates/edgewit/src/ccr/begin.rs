//! Starting a follower index (ADR 0087): what `_start` and the auto-follow rules (ADR 0089) both do. The leader's
//! metadata is read, the follower is created with its shards and mappings, and `replication.json` gets the follower,
//! bootstrapping. A remote cluster may take a minute not to answer, so the leader is asked first ([`ask`]), and the caller
//! takes the metadata lock only to create the follower ([`create`]), which it publishes afterwards.

use std::{path::Path, sync::Arc};

use axum::response::Response;
use edgewit_core::{
    catalog::IndexMeta, create_body::raise_limits, engine::Engine, error::IndexError,
};
use serde_json::{Map, Value, json};

use super::{
    leader,
    settings::Own,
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
    /// The settings it gets beside its leader's.
    pub settings: Own,
}

/// The metadata of `start.leader_index` on `remote`.
///
/// # Errors
///
/// 400 for a bad follower name or a replicated leader; 404 for a missing leader index; the leader's 403; 500 for a
/// leader that does not answer.
pub async fn ask(cluster: &Cluster, remote: &Remote, start: &Start) -> Result<IndexMeta, Response> {
    let leader_index = &start.leader_index;
    edgewit_core::name::validate(&start.index).map_err(OpenSearchError::from)?;
    let ask = leader::Ask {
        index: leader_index.clone(),
        since: None,
        size: 0,
        user: start.user.clone(),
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
    Ok(leader)
}

/// Makes `start.index` a follower of `leader`, which is `start.leader_index` on the remote cluster `alias`.
///
/// # Errors
///
/// 400 for a follower index that exists.
pub async fn create(
    engine: &Arc<Engine>,
    dir: &Path,
    alias: &str,
    leader: IndexMeta,
    start: Start,
) -> Result<(), Response> {
    let Start {
        index,
        leader_index,
        user,
        settings,
    } = start;
    let (engine, dir, alias) = (Arc::clone(engine), dir.to_path_buf(), alias.to_owned());
    blocking(move || {
        if engine.catalog().contains(&index) {
            return Err(IndexError::illegal_argument(format!(
                "Cant use same index again for replication. Delete the index:{index}"
            )));
        }
        let mut meta = engine.new_index(&index, &follower_body(&leader, &settings)?)?;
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
                settings,
            },
        );
        Ok(store::save(&dir, &followers)?)
    })
    .await?;
    Ok(())
}

/// The settings a follower takes from `leader`: its shards, replicas, refresh interval, and the analyzers and
/// similarities its mappings name.
pub(super) fn leader_settings(leader: &IndexMeta) -> Map<String, Value> {
    let mut settings = Map::from_iter([
        (
            "index.number_of_shards".to_owned(),
            json!(leader.settings.number_of_shards),
        ),
        (
            "index.number_of_replicas".to_owned(),
            json!(leader.settings.number_of_replicas),
        ),
    ]);
    if let Some(interval) = &leader.settings.refresh_interval {
        settings.insert("index.refresh_interval".to_owned(), json!(interval));
    }
    let shown = edgewit_core::render::index(leader);
    for group in ["analysis", "similarity"] {
        if let Some(named) = shown["settings"]["index"].get(group) {
            settings.insert(format!("index.{group}"), named.clone());
        }
    }
    settings
}

/// The create body of a follower of `leader` with settings `own` beside the leader's.
fn follower_body(leader: &IndexMeta, own: &Own) -> Result<Vec<u8>, IndexError> {
    let mut settings = leader_settings(leader);
    settings.extend(own.iter().map(|(key, value)| (key.clone(), json!(value))));
    let mappings = edgewit_core::render::index(leader)["mappings"].clone();
    let mut body = json!({"settings": settings, "mappings": mappings});
    raise_limits(&mut body)?;
    Ok(body.to_string().into_bytes())
}

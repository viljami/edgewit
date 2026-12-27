//! The job that reads databases: that of a new datasource at once, and all others again when their time has come. It runs on
//! a single node, or on the cluster manager, one database at a time, so that a small machine has time for its other work.

use std::{sync::Arc, time::Duration};

use super::database::{Datasource, Manifest, Place, Table};
use edgewit_core::search::now;
use tokio::{runtime::Handle, time::timeout};

use super::{
    fetch, settings,
    store::{INDEX, Kept, Sources, new_index},
};
use crate::{cluster_settings::Store, forward::run::Source, internal::Failed};

/// How often the job looks for work, unless a new datasource wakes it.
const EVERY: Duration = Duration::from_secs(10);

/// About how many bytes of a database are written at once at most.
const MOST: usize = 8 << 20;

/// Starts the job.
pub fn start(source: Source) {
    tokio::spawn(async move {
        loop {
            // Nobody woke it: the time has passed.
            let _ = timeout(EVERY, source.node.datasources.notified()).await;
            let is_there = || source.engine.catalog().get(INDEX).is_some();
            // While the cluster is read-only, its writes would be refused (ADR 0133).
            if !source.active() || source.node.settings.guards().blocked() || !is_there() {
                continue;
            }
            if let Err(failed) = run(&source).await {
                tracing::warn!("the datasources of ip2geo: {}", failed.reason);
            }
        }
    });
}

/// Reads the databases whose time has come.
async fn run(source: &Source) -> Result<(), Failed> {
    let sources = Sources::of(&source.node)?;
    let due = sources.all().await?.into_iter();
    for kept in due.filter(|kept| kept.source.is_due(now())) {
        let name = kept.source.name.clone();
        match update(&source.node.settings, &sources, kept).await {
            // Somebody changed or removed it meanwhile. If it is still there, its turn comes again.
            Err(failed) if failed.status == 409 => source.node.datasources.notify_one(),
            Err(failed) => tracing::warn!("the datasource [{name}]: {}", failed.reason),
            Ok(()) => {}
        }
    }
    Ok(())
}

/// Reads the manifest of `kept`, and its database when that is another one, and keeps what came of it.
async fn update(settings: &Arc<Store>, sources: &Sources, mut kept: Kept) -> Result<(), Failed> {
    let begun = now();
    // Those that a run left behind which did not come to its end.
    let left = kept.source.unused();
    sources.drop_all(&left).await?;
    let current = kept.source.current_index.clone();
    kept.source.indices = current.iter().cloned().collect();
    let found = async {
        fetch::check(settings, &kept.source.endpoint)
            .await
            .map_err(|refused| refused.reason().to_owned())?;
        let manifest = fetch::manifest(settings, &kept.source.endpoint).await?;
        Ok::<_, String>(kept.source.is_news(&manifest).then_some(manifest))
    };
    let manifest = match found.await {
        Ok(Some(manifest)) => manifest,
        Ok(None) => {
            kept.source.skipped(now());
            return sources.replace(&mut kept).await;
        }
        Err(why) => return give_up(sources, kept, &why).await,
    };
    let index = new_index(&kept.source.name)?;
    kept.source.indices.insert(index.clone());
    sources.replace(&mut kept).await?;
    let read = fill(settings, sources, &kept.source, &manifest, &index).await;
    let fields = match read {
        Ok(fields) => fields,
        Err(why) => {
            sources.drop_all(std::slice::from_ref(&index)).await?;
            kept.source.indices.remove(&index);
            return give_up(sources, kept, &why).await;
        }
    };
    let now = now();
    let source = &mut kept.source;
    source.succeeded(&index, &manifest, &fields, (now, now - begun));
    source.indices = [index.clone()].into();
    if let Err(failed) = sources.replace(&mut kept).await {
        sources.drop_all(&[index]).await?;
        return Err(failed);
    }
    sources.drop_all(current.as_slice()).await
}

/// Keeps that the database of `kept` could not be read, and says `why` in the log.
async fn give_up(sources: &Sources, mut kept: Kept, why: &str) -> Result<(), Failed> {
    let name = &kept.source.name;
    tracing::warn!("the database of the datasource [{name}] cannot be read: {why}");
    kept.source.failed(now());
    sources.replace(&mut kept).await
}

/// Writes the database of `manifest` into the new index `index`: the names of its fields.
async fn fill(
    settings: &Arc<Store>,
    sources: &Sources,
    source: &Datasource,
    manifest: &Manifest,
    index: &str,
) -> Result<Vec<String>, String> {
    let reason = |failed: Failed| failed.reason;
    sources.begin(index).await.map_err(reason)?;
    let most = usize::try_from(settings::number(settings, settings::BATCH)).unwrap_or(1);
    let (to, name, source) = (sources.clone(), index.to_owned(), source.clone());
    let runtime = Handle::current();
    let write = move |table: Table<'_>| {
        let fields = table.fields().to_vec();
        source.check(&fields)?;
        let write = |places| runtime.block_on(to.write(&name, places)).map_err(reason);
        let (mut places, mut size) = (Vec::new(), 0);
        for place in table {
            let place = place?;
            size += weight(&place);
            places.push(place);
            if places.len() >= most || size >= MOST {
                write(std::mem::take(&mut places))?;
                size = 0;
            }
        }
        if !places.is_empty() {
            write(places)?;
        }
        Ok(fields)
    };
    let fields = fetch::database(settings, manifest, write).await?;
    sources.end(index).await.map_err(reason)?;
    Ok(fields)
}

/// About how many bytes `place` has.
fn weight(place: &Place) -> usize {
    let known = place.known.iter();
    let known = known.map(|(name, value)| name.len() + value.as_str().map_or(0, str::len));
    place.network.len() + known.sum::<usize>()
}

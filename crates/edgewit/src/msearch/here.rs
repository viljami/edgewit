//! The searches of a request on a node without a cluster.

use std::{sync::Arc, time::Instant};

use axum::http::StatusCode;
use edgewit_core::{
    breaker::Held,
    engine::Engine,
    meter,
    stop::{self, Signal},
};
use serde_json::Value;
use tokio::runtime::Handle;

use super::{Item, finished, kept};
use crate::{
    error::OpenSearchError,
    insights::{Asked, Ended, cost::Usage},
    node::Node,
    preference::Only,
    search::{Searched, answer, cancel, options, rolled_up, searching},
    security::restrictions::Reader,
    tasks::search::BY_REQUEST,
    workload::{admission::Joined, jobs, pressure::Whole},
};

/// The searches of one group, with their places in the request.
type Batch = (Joined, Vec<(usize, Item)>);

/// The answers of `items` in their order, and what they count for in the memory of the node. The searches of a group run
/// one after another in one place of the pool, so they are refused together.
pub(super) async fn all(
    (engine, node): (&Arc<Engine>, &Arc<Node>),
    reader: &Reader,
    items: Vec<Result<Item, Value>>,
) -> (Vec<Value>, Vec<Held>) {
    let mut answers = vec![Value::Null; items.len()];
    let mut batches: Vec<Batch> = Vec::new();
    for (place, item) in items.into_iter().enumerate() {
        let item = match item {
            Ok(item) => item,
            Err(refused) => {
                answers[place] = refused;
                continue;
            }
        };
        let same = |batch: &&mut Batch| batch.0.id() == item.joined.id();
        match batches.iter_mut().find(same) {
            Some((_, batch)) => batch.push((place, item)),
            None => batches.push((item.joined.clone(), vec![(place, item)])),
        }
    }
    let mut held = Vec::new();
    for (joined, batch) in batches {
        let places: Vec<usize> = batch.iter().map(|(place, _)| *place).collect();
        let at = (Arc::clone(engine), Arc::clone(node), reader.clone());
        let handle = Handle::current();
        let searched = searching(move || {
            let mut held = Vec::new();
            let found: Vec<Value> = batch
                .into_iter()
                .map(|(_, item)| one(&at, &handle, item, &mut held))
                .collect();
            Ok((found, held))
        });
        let found = joined.run(searched).await;
        let (found, own) = found.unwrap_or_else(|refused: OpenSearchError| {
            (vec![refused.body(); places.len()], Vec::new())
        });
        held.extend(own);
        for (place, answer) in places.into_iter().zip(found) {
            answers[place] = answer;
        }
    }
    (answers, held)
}

/// The answer of `item`.
fn one(
    (engine, node, reader): &(Arc<Engine>, Arc<Node>, Reader),
    handle: &Handle,
    mut item: Item,
    held: &mut Vec<Held>,
) -> Value {
    let started = (Instant::now(), item.phases);
    let index = match options::available(engine, &item.options, &item.index) {
        Ok(Some(index)) => index,
        Ok(None) => return kept(options::nothing(), started, held),
        Err(refused) => return refused.body(),
    };
    let asked = Arc::new(Asked::new(&item.index, &item.parsed, &item.raw));
    let signal = Signal::inner();
    let stop = signal.clone();
    let listed = item.joined.list(&asked, move || stop.stop());
    let before = meter::so_far();
    let searched = Searched {
        index: &index,
        reader,
        only: &Only {
            routing: item.routing.clone(),
            ..Only::default()
        },
    };
    let (found, stopped) = stop::listening(&signal, || {
        stop::within(item.limit, || {
            rolled_up::rewrite(engine, &index, &mut item.parsed, &item.raw)?;
            answer(engine, &searched, &mut item.parsed, &item.raw)
        })
    });
    let is_cancelled = found.is_err() && signal.is_stopped();
    let found = found.map_err(|error| {
        OpenSearchError::from(if is_cancelled {
            let reason = listed.as_ref().and_then(Whole::reason);
            cancel::because(reason.as_deref().unwrap_or(BY_REQUEST), &index)
        } else {
            error
        })
    });
    // Its own `timeout` may have stopped it before.
    let expired = item
        .limit
        .filter(|limit| stopped && started.0.elapsed() >= *limit);
    if !matches!(&found, Err(err) if err.status() == StatusCode::NOT_FOUND) {
        let now = meter::so_far();
        let usage = Usage {
            node: node.id.clone(),
            number: jobs::number(node),
            nanos: now.0 - before.0,
            bytes: now.1 - before.1,
        };
        let ended = match &found {
            Ok(answer) if expired.is_none() => Ended::Answered(answer),
            _ if is_cancelled => Ended::Cancelled,
            _ => Ended::Failed,
        };
        item.joined.note(&asked, vec![usage], ended);
    }
    if let Some(limit) = expired {
        return OpenSearchError::from(cancel::expired(limit, &index)).body();
    }
    match found {
        Ok(answer) => {
            let done = (item.piped.as_ref(), item.noted.take());
            let by = (engine, node, reader.subject());
            match handle.block_on(finished(answer, done, by)) {
                Ok(answer) => kept(answer, started, held),
                Err(refused) => refused,
            }
        }
        Err(err) => err.body(),
    }
}

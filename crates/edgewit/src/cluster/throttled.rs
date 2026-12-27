//! `requests_per_second` in a cluster (ADR 0396): the data nodes that run the parts of a bulk job share its rate
//! equally, and `_rethrottle` of the job changes the rate of every part.

use axum::{
    body::Body,
    extract::Request,
    http::{HeaderValue, Method, Uri},
};
use edgewit_cluster::Member;
use edgewit_core::progress::{Progress, Rate};
use futures_util::future::join_all;
use serde_json::Value;

use super::{
    background::{last, replaced},
    route::{Context, forward},
};
use crate::tasks::{
    PARENT,
    rethrottle::{NAME, number, rate},
};

/// The rate of the bulk job that `uri` starts, if it has one.
pub(super) fn limit(uri: &Uri) -> Option<Rate> {
    let value = last(uri, NAME)?;
    let rate = rate(&[(NAME.to_owned(), value)]).ok()??;
    (rate != Rate::UNLIMITED).then_some(rate)
}

/// `uri` for each of `parts` that share its rate.
pub(super) fn shared(uri: &Uri, parts: usize) -> Uri {
    let shared = limit(uri).and_then(|rate| replaced(uri, NAME, &share(rate, parts).to_string()));
    shared.unwrap_or_else(|| uri.clone())
}

/// How many nodes share a rate: the data nodes, which are `others` and this one if it is one. A node without data has
/// nothing to do for the job.
pub(super) fn sharers(context: &Context, others: &[Member]) -> usize {
    let here = usize::from(context.cluster.local.is_data());
    (others.len() + here).max(1)
}

fn share(rate: Rate, parts: usize) -> Value {
    number(rate.shared_by(u16::try_from(parts).unwrap_or(u16::MAX)))
}

/// `merged`, the answers of all parts, with the rate of the whole.
pub(super) fn whole(merged: &mut Value, rate: Rate) {
    if merged.get(NAME).is_some() {
        merged[NAME] = number(rate);
    }
}

/// The rate that the parts of a job have, to be told when it changes.
pub(super) struct Told {
    rate: Rate,
    parent: String,
}

impl Told {
    pub(super) fn new(uri: &Uri, parent: &str) -> Self {
        Self {
            rate: limit(uri).unwrap_or(Rate::UNLIMITED),
            parent: parent.to_owned(),
        }
    }

    pub(super) fn rate(&self) -> Rate {
        self.rate
    }

    /// Tells the parts here and on `others` the rate of `progress`, the job's, once it is another one.
    pub(super) async fn follow(
        &mut self,
        progress: &Progress,
        context: &Context,
        others: &[Member],
    ) {
        let rate = progress.pace().throttle().rate;
        if rate == self.rate {
            return;
        }
        self.rate = rate;
        let parts = sharers(context, others);
        let share = share(rate, parts);
        let mine = rate.shared_by(u16::try_from(parts).unwrap_or(u16::MAX));
        let parent = self.parent.as_str();
        context
            .cluster
            .running
            .rethrottle(mine, |_, of| of == Some(parent));
        let path = format!("/_reindex/{parent}/_rethrottle?{NAME}={share}");
        join_all(others.iter().map(|member| {
            let mut request = Request::new(Body::empty());
            *request.method_mut() = Method::POST;
            if let Ok(uri) = path.parse() {
                *request.uri_mut() = uri;
            }
            if let Ok(value) = HeaderValue::from_str(parent) {
                request.headers_mut().insert(PARENT, value);
            }
            async move { drop(forward(context, member, request).await) }
        }))
        .await;
    }
}

#[cfg(test)]
mod tests;

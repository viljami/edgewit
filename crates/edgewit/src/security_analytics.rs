//! Security analytics (ADR 0423): `_plugins/_security_analytics`, as OpenSearch's plugin answers it. What a Sigma rule is
//! and which documents it is about is `edgewit-sigma`, and what a detector is `edgewit-siem`. Here are the API of the
//! rules ([`rules`]), of the detectors ([`detectors`]), of what they found ([`found`]) and of which findings belong
//! together ([`correlations`], ADR 0424), a detector that is ready to run ([`watch`]), and what happens to its findings
//! ([`correlate`]). The file, the runs and the indices are those of [`crate::alerting`].

pub(crate) mod correlate;
pub mod correlations;
pub mod detectors;
pub mod found;
pub mod rules;
pub(crate) mod watch;

use axum::{
    http::{Method, Uri},
    response::Response,
};
use edgewit_find::{Entry, Finder};
use edgewit_siem::{Kind, Refusal, detector::SINCE};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    alerting::{parse, store},
    documented,
    error::OpenSearchError,
    params, render,
    state::AppState,
};

/// The start of the paths.
pub const PATH: &str = "/_plugins/_security_analytics";

type Params = Vec<(String, String)>;

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::POST], routes!(rules::create)))
        .routes(documented(
            &[Method::PUT, Method::DELETE],
            routes!(rules::update, rules::delete),
        ))
        .routes(documented(&[Method::POST], routes!(rules::search)))
        .routes(documented(&[Method::GET], routes!(rules::categories)))
        .routes(documented(&[Method::POST], routes!(detectors::create)))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(detectors::get, detectors::update, detectors::delete),
        ))
        .routes(documented(&[Method::POST], routes!(detectors::search)))
        .routes(documented(&[Method::POST], routes!(found::acknowledge)))
        .routes(documented(&[Method::GET], routes!(found::alerts)))
        .routes(documented(&[Method::GET], routes!(found::findings)))
        .routes(documented(&[Method::POST], routes!(correlations::create)))
        .routes(documented(
            &[Method::PUT, Method::DELETE],
            routes!(correlations::update, correlations::delete),
        ))
        .routes(documented(&[Method::POST], routes!(correlations::search)))
        .routes(documented(&[Method::GET], routes!(correlations::list)))
        .routes(documented(&[Method::GET], routes!(correlations::near)))
}

/// Something that is kept, as a search shows it: its version, its sequence number and its source.
struct Hit {
    version: u64,
    seq_no: u64,
}

/// What the search `body` finds in `kept`, which OpenSearch keeps in `index`.
fn search(
    finder: &Finder,
    index: &str,
    body: &[u8],
    kept: Vec<(Entry, Hit)>,
) -> Result<Value, OpenSearchError> {
    let body = parse(body)?;
    let (entries, hits): (Vec<Entry>, Vec<Hit>) = kept.into_iter().unzip();
    let (total, page) = finder.find(&body, &entries).map_err(Refusal::bad)?;
    let hits = page.into_iter().map(|at| {
        json!({
            "_index": index,
            "_id": entries[at].id,
            "_version": hits[at].version,
            "_seq_no": hits[at].seq_no,
            "_primary_term": 1,
            "_score": 1.0,
            "_source": entries[at].source,
        })
    });
    Ok(edgewit_find::answer(total, &hits.collect::<Vec<_>>()))
}

/// Checks that the search has a body.
fn needs_search(body: &[u8]) -> Result<(), OpenSearchError> {
    if body.is_empty() {
        let reason = "request body or source parameter is required";
        return Err(edgewit_core::error::IndexError::parse(reason).into());
    }
    Ok(())
}

/// Applies `edit` to what is kept, once every node of the cluster knows rules and detectors.
async fn change<T: Send + 'static>(
    state: &AppState,
    edit: impl FnOnce(&mut store::Monitors) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, OpenSearchError> {
    state.engine.check_since("security analytics", SINCE)?;
    store::change(state, edit).await
}

/// Checks the parameters, of which `known` can be there, and answers whether the JSON is to be pretty.
fn checked(uri: &Uri, query: &Params, known: &[&str]) -> Result<bool, Response> {
    params::check(uri, query, known)?;
    render::is_pretty(query)
}

/// A new id.
fn new_id() -> Result<String, OpenSearchError> {
    let id = edgewit_core::id::generate();
    id.map_err(|err| Refusal::new(500, Kind::Plugin, err.to_string()).into())
}

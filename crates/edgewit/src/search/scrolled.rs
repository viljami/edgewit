//! The search of a `_delete_by_query`, `_update_by_query` or `_reindex`: OpenSearch reads its matches with a scroll, so
//! what a scroll refuses is refused here too (ADR 0479).

use axum::body::Bytes;
use edgewit_core::{
    error::{ErrorKind, IndexError},
    json_tree::{Kind, Node},
    search::{hybrid, request, request::SearchRequest},
};
use serde_json::json;

use super::{in_body, timeout};
use crate::{error::OpenSearchError, params};

/// The parameters of a request by query that go into its body.
pub(crate) const PARAMS: &[&str] = &["from", "search_timeout", "sort", "terminate_after"];

/// `body` with [`PARAMS`] from the URL.
///
/// # Errors
///
/// A 400 for a value that is none of its parameter's.
pub(crate) fn from_url(query: &[(String, String)], body: Bytes) -> Result<Bytes, OpenSearchError> {
    let mut body = body;
    if let Some(from) = params::int(query, "from")? {
        body = timeout::with(&body, "from", &json!(from)).into();
    }
    params::time_value(query, "search_timeout")?;
    if let Some(given) = params::last(query, "search_timeout") {
        body = timeout::with(&body, "timeout", &json!(given)).into();
    }
    if let Some(limit) = in_body::terminate_after(query)? {
        body = timeout::with(&body, "terminate_after", &json!(limit)).into();
    }
    Ok(in_body::sorted(query, body))
}

/// A search whose matches are read page by page.
pub(crate) struct Scrolled {
    pub search: SearchRequest,
    /// Its `size`: how many documents a page has.
    pub size: Option<usize>,
    /// What OpenSearch does not allow in it, in its order.
    pub mistakes: Vec<String>,
}

impl Scrolled {
    /// The search of `body`, which has nothing but a search; `is_cached` when the URL asks for the request cache.
    ///
    /// # Errors
    ///
    /// Those of a search body, and a 400 for a `hybrid`.
    pub fn parse(body: &Node, is_cached: bool) -> Result<Self, IndexError> {
        let given = |name: &str| {
            let fields = body.fields().unwrap_or_default().iter();
            fields.rev().find(|field| field.name == name)
        };
        // Pages pinned to a point in time are none of a scroll.
        let is_pinned = given("pit").is_some();
        let fields = body.fields().unwrap_or_default().iter();
        let fields = fields.filter(|field| field.name != "pit").cloned();
        let node = Node {
            kind: Kind::Object(fields.collect()),
            ..body.clone()
        };
        let mut search = request::search(Some(&node), None, None)?;
        if search.hybrid.is_some() {
            return Err(hybrid::no_scroll());
        }
        if given("track_total_hits").is_none() {
            search.track_total_hits = Some(u64::MAX);
        }
        let mut mistakes = mistakes(&search, (is_cached, is_pinned));
        let more = [
            (given("from").is_some(), "from"),
            (given("stored_fields").is_some(), "stored_fields"),
        ];
        let more = more.into_iter().filter(|(is_given, _)| *is_given);
        mistakes.extend(more.map(|(_, name)| format!("{name} is not supported in this context")));
        let size = given("size").map(|_| usize::try_from(search.size).unwrap_or(usize::MAX));
        Ok(Self {
            search,
            size,
            mistakes,
        })
    }

    /// Adds OpenSearch's mistake for a `slice` beside `slices`, which cuts the request too.
    pub fn check_slices(&mut self, query: &[(String, String)]) {
        if slices(query) != Some(1) && self.search.slice.is_some() {
            let both = "can't specify both manual and automatic slicing at the same time";
            self.mistakes.push(both.to_owned());
        }
    }
}

/// The `slices` of `query`, into how many parts OpenSearch cuts a request: `None` when it chooses itself. A value that is
/// none was refused before (`params::checked`).
pub(crate) fn slices(query: &[(String, String)]) -> Option<i64> {
    params::last(query, "slices").map_or(Some(1), |slices| slices.parse().ok())
}

/// What of `parsed` OpenSearch does not allow in a scroll, in its order; the flags say whether it asks for the request
/// cache, and whether it names a point in time.
pub(super) fn mistakes(
    parsed: &SearchRequest,
    (is_cached, is_pinned): (bool, bool),
) -> Vec<String> {
    let shard_doc = super::pit::shard_doc(parsed, is_pinned);
    let is_by_shard = parsed.sort.iter().any(|key| key.field == "_shard_doc");
    let mistakes = [
        (
            parsed.track_total_hits != Some(u64::MAX),
            "disabling [track_total_hits] is not allowed in a scroll context",
        ),
        (
            parsed.from > 0,
            "using [from] is not allowed in a scroll context",
        ),
        (parsed.size == 0, "[size] cannot be [0] in a scroll context"),
        (
            !parsed.rescore.is_empty(),
            "using [rescore] is not allowed in a scroll context",
        ),
        (
            is_cached,
            "[request_cache] cannot be used in a scroll context",
        ),
        (
            is_pinned,
            "using [point in time] is not allowed in a scroll context",
        ),
        (
            is_by_shard,
            "_shard_doc cannot be used with scroll. Use PIT + search_after instead.",
        ),
    ];
    let mistakes = mistakes.into_iter().filter(|(wrong, _)| *wrong);
    mistakes
        .map(|(_, mistake)| mistake.to_owned())
        .chain(shard_doc)
        .collect()
}

/// What the shards of `index` refuse of `parsed` in a scroll.
///
/// # Errors
///
/// OpenSearch's `search_exception`.
pub(crate) fn check_on_shards(parsed: &SearchRequest, index: &str) -> Result<(), IndexError> {
    let why = if parsed.search_after.is_some() {
        "`search_after` cannot be used in a scroll context."
    } else if parsed.collapse.is_some() {
        "cannot use `collapse` in a scroll context"
    } else {
        return Ok(());
    };
    Err(IndexError::of(ErrorKind::SearchException, why).on_shard(index))
}

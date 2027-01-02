//! A search in two steps: [`Prepared::new`] reads the request and refuses what no index has to be asked about, and
//! [`Prepared::run`] searches. `_search` does one after the other; an asynchronous search (ADR 0320) answers a refused
//! request at once and runs the rest in the background.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::response::Response;
use edgewit_core::search::{
    hybrid,
    request::{SearchRequest, Verbose},
};
use serde_json::{Map, Value, json};

use super::{
    Request, Sent, accepted, cancel, check_with, options, phases,
    piped::{self, Asked, Piped},
    pit, run,
    scroll::{self, Holders},
    search_type, timeout, whole,
};
use crate::{
    cluster::ccs,
    error::OpenSearchError,
    indices::reject_path,
    insights, params,
    preference::Preference,
    render,
    ubi::{self, Noted},
    workload::admission::{self, Joined},
};

/// The point in time a search reads: its id and the keep-alive to renew it to.
type Pit = (String, Option<String>);

/// A search that is ready to run.
pub(crate) struct Prepared {
    held: Holders,
    request: Request,
    parsed: SearchRequest,
    piped: Option<Piped>,
    noted: Option<Noted>,
    pit: Option<Pit>,
    preference: Preference,
    started: Instant,
    /// Its workload group.
    joined: Joined,
    /// How long it may take before it fails.
    limit: Option<Duration>,
    /// Whether its answer says how long each phase took.
    phases: bool,
}

/// How a search's answer is written.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shown {
    pub pretty: bool,
    /// `hits.total` as a plain number.
    pub as_int: bool,
}

impl Shown {
    /// `body`, the answer of a search, as the response.
    pub fn render(self, mut body: Value) -> Response {
        if self.as_int {
            options::plain_total(&mut body);
        }
        render::json(&body, self.pretty)
    }
}

impl Prepared {
    /// Reads `request`, which may have the parameters `more` besides those of a search.
    ///
    /// # Errors
    ///
    /// A 400 for a value, a body or a query that OpenSearch refuses before it asks an index.
    pub async fn new(
        held: Holders,
        mut request: Request,
        more: &[&str],
    ) -> Result<(Self, Shown), Response> {
        let started = Instant::now();
        reject_path(&request.method, request.uri.path(), &request.index)?;
        check_with(&request.uri, &request.query, more)?;
        let pit = pit::take(&request.body)?.map(|(rest, id, keep)| {
            request.body = rest;
            (id, keep)
        });
        accepted::check(&request.query)?;
        let index = if request.indexless {
            ""
        } else {
            &request.index
        };
        let joined = admission::joined(&held.node, index);
        let limit = joined.limit(cancel::asked(&request.query)?);
        let phases = phases::asked(&request.query)?;
        let as_int = options::total_as_int(&request.query)?;
        request.body = options::with_url(&request.query, as_int, request.body)?;
        let pretty = render::is_pretty(&request.query)?;
        let mut preference = Preference::parse(&request.query).map_err(OpenSearchError::from)?;
        let dfs = search_type(params::last(&request.query, "search_type"))?;
        let (noted, piped, mut parsed) = pipeline(&held, &mut request).await?;
        if let Some(piped) = &piped {
            preference.routing = piped.routing();
        }
        parsed.dfs = dfs;
        parsed.kept = params::boolean(&request.query, "request_cache")?;
        hybrid::check(&parsed).map_err(OpenSearchError::from)?;
        parsed.names = params::boolean(&request.query, "typed_keys")?.into();
        parsed.whole = whole::asked(&request.query)?;
        if let Some(source) = options::source(&request.query)? {
            // The other nodes read it in the body.
            request.body = timeout::with(&request.body, "_source", &source.as_value()).into();
            parsed.source = source;
        }
        if params::last(&request.query, "scroll").is_none() {
            request.body = joined.time_out(&mut parsed, request.body);
        }
        if pit.is_some() && !request.indexless {
            return Err(pit::on_index_path().into());
        }
        let prepared = Self {
            held,
            request,
            parsed,
            piped,
            noted,
            pit,
            preference,
            started,
            joined,
            limit,
            phases,
        };
        Ok((prepared, Shown { pretty, as_int }))
    }

    /// Whether it asks for suggestions and nothing else.
    pub fn only_suggests(&self) -> bool {
        let body = serde_json::from_slice::<Map<String, Value>>(&self.request.body);
        self.parsed.suggest.is_some()
            && self.parsed.aggs.is_none()
            && body.is_ok_and(|body| !body.contains_key("query"))
    }

    /// The number of shards it reads, as far as the names of its indices tell.
    pub fn shards(&self) -> usize {
        let catalog = self.held.engine.catalog();
        let names = catalog.resolve(&self.request.index).unwrap_or_default();
        let metas = names.iter().filter_map(|name| catalog.get(name));
        metas
            .map(|meta| meta.settings.number_of_shards as usize)
            .sum()
    }

    /// Searches: the answer, before [`Shown::render`].
    ///
    /// # Errors
    ///
    /// Those of the search: a missing index, a query that does not fit the mapping.
    pub async fn run(mut self) -> Result<Value, Response> {
        let (whole, started, phases) = (self.parsed.whole, self.started, self.phases);
        let searched = Instant::now();
        let (noted, engine) = (self.noted.take(), Arc::clone(&self.held.engine));
        let (node, reader) = (Arc::clone(&self.held.node), self.request.reader.clone());
        let (piped, answer) = Box::pin(self.answer()).await;
        let mut body = answer?;
        if phases {
            phases::show(&mut body, searched.elapsed());
        }
        if whole {
            whole::in_time(&body)?;
        }
        if let Some(piped) = &piped {
            piped.finish(&mut body, (&node, reader.subject())).await?;
        }
        if let Some(noted) = noted {
            let id = noted.keep(&engine, &node, &body)?;
            ubi::show(&mut body, &id);
        }
        body["took"] = json!(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
        Ok(body)
    }

    /// What the indices answer, and the pipeline that the answer goes through.
    async fn answer(self) -> (Option<Piped>, Result<Value, Response>) {
        let Self {
            held,
            request,
            parsed,
            piped,
            pit,
            preference,
            joined,
            limit,
            ..
        } = self;
        let index = request.index.clone();
        let named = if request.indexless { "" } else { &index };
        let asked = insights::Asked::new(named, &parsed, &request.body);
        let asked = asked.scrolled(params::last(&request.query, "scroll"));
        let search = search(held, request, parsed, pit, preference);
        let search = cancel::within(limit, &index, Box::pin(search));
        (piped, joined.run_noted(asked, search).await)
    }
}

async fn search(
    held: Holders,
    request: Request,
    parsed: SearchRequest,
    pit: Option<Pit>,
    preference: Preference,
) -> Result<Value, Response> {
    if let Some(pit) = pit {
        return pit::search_in(held, pit, parsed, (&request.body, &request.reader)).await;
    }
    if let Some(keep) = params::last(&request.query, "scroll").map(str::to_owned) {
        let owner = (request.user, request.reader);
        let opened = (request.index, request.body);
        return scroll::start(held, owner, opened, parsed, (&keep, preference)).await;
    }
    let Holders {
        engine, cluster, ..
    } = held;
    let remote = cluster
        .as_ref()
        .is_some_and(|cluster| ccs::names_remote(cluster, &request.index));
    let index = if remote {
        request.index
    } else {
        let Some(index) = options::available(&engine, &request.query, &request.index)? else {
            return Ok(options::nothing());
        };
        index
    };
    let sent = Sent {
        index,
        raw: request.body,
        reader: request.reader,
        preference,
    };
    run(&engine, cluster.as_ref(), parsed, sent).await
}

/// What `request` says about its user, its pipeline and the search it makes, which `request` then has as its body.
async fn pipeline(
    held: &Holders,
    request: &mut Request,
) -> Result<(Option<Noted>, Option<Piped>, SearchRequest), OpenSearchError> {
    let (own, body) = piped::take(std::mem::take(&mut request.body));
    let asked = Asked {
        named: params::last(&request.query, "search_pipeline"),
        own,
        index: (!request.indexless).then_some(request.index.as_str()),
        routing: params::last(&request.query, "routing").map(str::to_owned),
    };
    let mut parsed = piped::first(&body)?;
    if let Some(verbose) = params::boolean(&request.query, "verbose_pipeline")? {
        parsed.verbose_pipeline = Verbose(verbose);
    }
    let (noted, body) = ubi::take(&mut parsed, body);
    let by = (&*held.node, request.reader.subject());
    let (piped, parsed, body) =
        Box::pin(Piped::prepare(by, &held.engine, asked, (parsed, body))).await?;
    if let Some(piped) = &piped
        && let Some(index) = piped.index(&held.engine, by.1)?
    {
        request.index = index;
        request.indexless = false;
    }
    request.body = body;
    Ok((noted, piped, parsed))
}

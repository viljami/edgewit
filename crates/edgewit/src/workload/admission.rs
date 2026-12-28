//! Which group a search is in, and whether it may run. The group is in the header `workloadGroupId`, which the nodes of
//! a cluster pass on to each other with the parts of a search.

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::Bytes,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::Response,
};
use edgewit_core::{
    error::{ErrorKind, IndexError},
    search::request::SearchRequest,
};
use edgewit_security::Subject;
use edgewit_workload::{
    group::{Group, Mode},
    limits::Resource,
    matching::Search,
    search_settings::{self, CANCEL_AFTER, TIMEOUT},
};
use serde_json::Value;
use tokio::sync::Notify;

use super::{
    permit::{self, Permit},
    pressure::{Halt, Whole},
    settings::{self, Mode as Management},
};
use crate::{
    error::OpenSearchError,
    insights::{
        Asked, Ended,
        cost::{Costs, Usage},
        record::Who,
    },
    node::Node,
    search::{cancel, timeout},
    security::Caller,
    tasks::{
        self,
        search::{self as listed, BY_REQUEST},
    },
};

/// The header that names a group by its id.
const HEADER: HeaderName = HeaderName::from_static("workloadgroupid");

/// Where a request stands.
#[derive(Clone)]
struct Place {
    node: Arc<Node>,
    /// The header.
    id: Option<HeaderValue>,
    user: Option<Arc<Subject>>,
    /// Whether it is a part of a search that was let in.
    is_admitted: bool,
    /// What the parts of the search cost.
    costs: Costs,
    /// The task that this is a part of, and the indices that it searches (ADR 0413).
    task: Option<(String, Arc<str>)>,
}

tokio::task_local! {
    static CURRENT: Place;
}

/// `router`, whose searches are in the groups that their headers name.
pub(crate) fn layer<S: Clone + Send + Sync + 'static>(
    router: Router<S>,
    node: Arc<Node>,
) -> Router<S> {
    router.layer(middleware::from_fn_with_state(node, keep))
}

/// [`layer`] for the requests of other nodes, which hear what their part of a search cost here.
pub(crate) fn layer_between<S: Clone + Send + Sync + 'static>(
    router: Router<S>,
    node: Arc<Node>,
) -> Router<S> {
    router.layer(middleware::from_fn_with_state(node, keep_telling))
}

async fn keep(State(node): State<Arc<Node>>, request: Request, next: Next) -> Response {
    run_in((Costs::default(), None), node, request, next).await
}

async fn keep_telling(State(node): State<Arc<Node>>, request: Request, next: Next) -> Response {
    let costs = Costs::default();
    let parent = request.headers().get(tasks::PARENT);
    let parent = parent.and_then(|id| id.to_str().ok());
    let task = parent.map(|id| (id.to_owned(), Arc::default()));
    let mut response = run_in((costs.clone(), task), node, request, next).await;
    costs.write(response.headers_mut());
    response
}

async fn run_in(
    (costs, task): (Costs, Option<(String, Arc<str>)>),
    node: Arc<Node>,
    request: Request,
    next: Next,
) -> Response {
    let caller = request.extensions().get::<Caller>();
    let place = Place {
        node,
        id: request.headers().get(HEADER).cloned(),
        user: caller.map(|caller| Arc::clone(&caller.0)),
        is_admitted: false,
        costs,
        task,
    };
    CURRENT.scope(place, next.run(request)).await
}

/// The headers for a request to another node, which does a part of the search that runs here.
pub(crate) fn headers() -> HeaderMap {
    let mut headers = crate::opaque_id::headers();
    let _ = CURRENT.try_with(|place| {
        headers.extend(place.id.clone().map(|id| (HEADER, id)));
        let task = place.task.as_ref();
        let task = task.and_then(|(id, _)| HeaderValue::from_str(id).ok());
        headers.extend(task.map(|id| (HeaderName::from_static(tasks::PARENT), id)));
    });
    headers
}

/// Notes what the part of a search cost that `node` did, as the `headers` of its answer say.
pub(crate) fn note_cost(node: &str, headers: &HeaderMap) {
    let _ = CURRENT.try_with(|place| place.costs.read(node, headers));
}

/// A search, and the group that it is in.
#[derive(Clone)]
pub(crate) struct Joined {
    place: Place,
    group: Option<Group>,
}

/// The place of the search that runs here, if one does.
pub(super) fn current() -> Option<Joined> {
    let place = CURRENT.try_with(Clone::clone).ok()?;
    Some(Joined::at(place))
}

/// The group of the search of `indices`, a list as in its request, that starts here, on `node`: the one that its header
/// names, or else the one that the rules find.
pub(crate) fn joined(node: &Arc<Node>, indices: &str) -> Joined {
    let place = CURRENT.try_with(Clone::clone).ok();
    let mut place = place.unwrap_or_else(|| Place {
        node: Arc::clone(node),
        id: None,
        user: None,
        is_admitted: false,
        costs: Costs::default(),
        task: None,
    });
    if place.id.is_none() && !place.is_admitted {
        place.id = place.found(indices);
    }
    Joined::at(place)
}

impl Place {
    /// The id of the group that the rules put a search of `indices` in.
    fn found(&self, indices: &str) -> Option<HeaderValue> {
        let kept = self.node.workload.kept();
        if kept.rules.is_empty() || Management::of(&self.node.settings) == Management::Disabled {
            return None;
        }
        let principals = self.user.as_ref().map(|user| {
            let roles = user.roles().iter().map(|role| format!("role|{role}"));
            let name = format!("username|{}", user.user.name);
            std::iter::once(name).chain(roles).collect()
        });
        let indices = indices.split(',').filter(|index| !index.is_empty());
        let search = Search {
            principals,
            indices: indices.map(str::to_owned).collect(),
        };
        HeaderValue::from_str(kept.rules.group_of(&search)?).ok()
    }
}

/// OpenSearch's 429.
fn refused(reason: String) -> OpenSearchError {
    IndexError::of(ErrorKind::RejectedExecutionException, reason).into()
}

/// Counts a search as done when it ends, however it does.
struct Done(Arc<super::tally::Tally>);

impl Drop for Done {
    fn drop(&mut self) {
        self.0.completed();
    }
}

impl Joined {
    fn at(place: Place) -> Self {
        let id = place.id.as_ref().and_then(|id| id.to_str().ok());
        let group = id.and_then(|id| place.node.workload.group(id));
        Self { place, group }
    }

    pub(super) fn node(&self) -> &Arc<Node> {
        &self.place.node
    }

    pub(super) fn group(&self) -> Option<&Group> {
        self.group.as_ref()
    }

    pub(super) fn costs(&self) -> &Costs {
        &self.place.costs
    }

    /// The task that this is a part of, and the indices that it searches.
    pub(super) fn task(&self) -> Option<&(String, Arc<str>)> {
        self.place.task.as_ref()
    }

    /// Who asks for the search.
    fn who(&self) -> Who {
        let who = Who {
            node: self.node().id.clone(),
            group: self.id().to_owned(),
            label: crate::opaque_id::current(),
            user: None,
        };
        who.with_user(self.place.user.as_deref())
    }

    /// Lists the search `asked` as a task, which `stop` stops; none before the API of the node is built.
    pub(crate) fn list(
        &mut self,
        asked: &Arc<Asked>,
        stop: impl Fn() + Send + Sync + 'static,
    ) -> Option<Whole> {
        let tasks = self.node().tasks.get()?;
        let described = Arc::clone(asked);
        let describe = Box::new(move || described.description());
        let halt = Arc::new(Halt::new(Box::new(stop)));
        let halted = Arc::clone(&halt);
        let stop = Box::new(move || {
            halted.cancel(BY_REQUEST.to_owned());
        });
        let search = listed::Search::whole(self.who(), describe, stop);
        let outer = self.task().map(|(id, _)| id.clone());
        let running = listed::start(tasks, search, outer);
        self.place.task = Some((running.id(), asked.indices.as_str().into()));
        Some(Whole::start(self, running, halt))
    }

    /// Notes the search `asked`, which cost `usages` and has the `answer`, if it is among the top ones.
    pub(crate) fn note(&self, asked: &Asked, usages: Vec<Usage>, ended: Ended<'_>) {
        let node = self.node();
        let task = self.task().map(|(id, _)| id.as_str());
        let done = (usages, ended);
        node.insights
            .note(&node.settings, (asked, task), || self.who(), done);
    }

    /// [`Self::run`] for the search `asked`, which counts for the top ones.
    ///
    /// # Errors
    ///
    /// Those of [`Self::run`].
    pub(crate) fn run_noted(
        mut self,
        asked: Asked,
        search: impl Future<Output = Result<Value, Response>>,
    ) -> impl Future<Output = Result<Value, Response>> {
        let costs = Costs::default();
        self.place.costs = costs.clone();
        let asked = Arc::new(asked);
        let halt = Arc::new(Notify::new());
        let stop = Arc::clone(&halt);
        // One that is stopped before it waits is stopped as well.
        let running = self.list(&asked, move || stop.notify_one());
        let search = self.clone().run(search);
        async move {
            let result = tokio::select! {
                result = search => Some(result),
                () = halt.notified() => None,
            };
            let reason = running.as_ref().and_then(Whole::reason);
            drop(running);
            let Some(result) = result else {
                self.note(&asked, costs.take(), Ended::Cancelled);
                let reason = reason.as_deref().unwrap_or(BY_REQUEST);
                return Err(OpenSearchError::from(cancel::because(reason, &asked.indices)).into());
            };
            // An index that is missing is found missing before anything is searched.
            let is_missing = |refused: &Response| refused.status() == StatusCode::NOT_FOUND;
            if !result.as_ref().is_err_and(is_missing) {
                let ended = result.as_ref().map_or(Ended::Failed, Ended::Answered);
                self.note(&asked, costs.take(), ended);
            }
            result
        }
    }

    /// The id that the search counts under.
    pub(crate) fn id(&self) -> &str {
        self.group
            .as_ref()
            .map_or(edgewit_workload::DEFAULT_GROUP, |group| &group.id)
    }

    /// Gives `parsed`, sent as `body`, the timeout of its group, unless it has its own, or else that of the node.
    pub(crate) fn time_out(&self, parsed: &mut SearchRequest, body: Bytes) -> Bytes {
        let settings = self.group.as_ref().map(|group| &group.settings);
        let own = settings.and_then(|settings| {
            let limit = search_settings::time(settings, TIMEOUT)?;
            let holds = parsed.timeout.is_none() || search_settings::overrides(settings);
            holds.then_some(limit)
        });
        match own {
            Some(limit) => timeout::put(parsed, &body, limit),
            None => timeout::or_default(parsed, body),
        }
    }

    /// How long the search may take, which says `asked` itself, if it says anything.
    pub(crate) fn limit(&self, asked: Option<cancel::Limit>) -> Option<Duration> {
        let settings = self.group.as_ref().map(|group| &group.settings);
        let own = settings.and_then(|settings| {
            let (_, limit) = search_settings::time(settings, CANCEL_AFTER)?;
            let holds = asked.is_none() || search_settings::overrides(settings);
            holds.then_some(cancel::Limit(Some(limit)))
        });
        own.or(asked)
            .map_or_else(cancel::default, |cancel::Limit(limit)| limit)
    }

    /// Runs `search` once its group lets it. A part of another search is let in with that one.
    ///
    /// # Errors
    ///
    /// OpenSearch's 429 when its group is past its limits, and those of `search`.
    pub(crate) fn run<T, E: From<OpenSearchError>>(
        self,
        search: impl Future<Output = Result<T, E>>,
    ) -> impl Future<Output = Result<T, E>> {
        let search = Box::pin(search);
        async move {
            if self.place.is_admitted {
                return search.await;
            }
            self.refuse_contended()?;
            let _permit = self.permit().await?;
            let _done = Done(self.node().workload.tally(self.id()));
            let place = Place {
                is_admitted: true,
                ..self.place
            };
            CURRENT.scope(place, search).await
        }
    }

    fn is_enforced(&self) -> bool {
        Management::of(&self.node().settings) == Management::Enabled
    }

    /// Refuses the search when its group used more than its limits at the last look.
    ///
    /// # Errors
    ///
    /// OpenSearch's 429, which names the resource.
    pub(super) fn refuse_contended(&self) -> Result<(), OpenSearchError> {
        let Some(group) = self.group.as_ref().filter(|_| self.is_enforced()) else {
            return Ok(());
        };
        let node = self.node();
        let is_exempt = match group.mode {
            Mode::Monitor => true,
            Mode::Soft => !super::state::lock(&node.workload.jobs).is_in_duress(),
            Mode::Enforced => false,
        };
        if is_exempt {
            return Ok(());
        }
        let tally = node.workload.tally(&group.id);
        let mut counts = tally.counts();
        for resource in Resource::MEASURED {
            let Some(limit) = group.limits.get(&resource) else {
                continue;
            };
            let limit = limit * settings::threshold(&node.settings, resource, false);
            let used = counts.of(resource);
            if limit < used.current_usage {
                used.rejections += 1;
                let reason = format!(
                    "WorkloadGroup {id} is already contended. {} limit is breaching for workload group {id}, {limit} < \
                     {}, wlm mode is {}. ",
                    resource.name().to_ascii_uppercase(),
                    used.current_usage,
                    group.mode.shouted(),
                    id = group.id,
                );
                counts.total_rejections += 1;
                return Err(refused(reason));
            }
        }
        Ok(())
    }

    /// Counts the search among those that run at once in its group.
    async fn permit(&self) -> Result<Option<Permit>, OpenSearchError> {
        let Some(group) = self.group.as_ref().filter(|_| self.is_enforced()) else {
            return Ok(None);
        };
        let (user, roles) = self.place.user.as_ref().map_or((None, Vec::new()), |who| {
            let roles = who.roles().iter().cloned().collect();
            (Some(who.user.name.as_str()), roles)
        });
        let Some(sharer) = group.throttling.sharer(user, &roles) else {
            return Ok(None);
        };
        let node = self.node();
        let breach = match permit::take(node, &group.throttling, sharer.key(&group.id)).await {
            Ok(permit) => return Ok(Some(permit)),
            Err(breach) => breach,
        };
        let tally = node.workload.tally(&group.id);
        if group.mode == Mode::Monitor {
            tally.counts().total_would_throttle += 1;
            return Ok(None);
        }
        tally.counts().total_throttled += 1;
        let who = sharer.described(&group.name);
        Err(refused(group.throttling.refusal(&who, breach)))
    }
}

#[cfg(test)]
mod tests;

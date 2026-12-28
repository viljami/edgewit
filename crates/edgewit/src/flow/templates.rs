//! The API of the templates: `_plugins/_flow_framework/workflow`.

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::id;
use edgewit_flow::{Refusal, check, registry, steps as kinds, template::Template};
use serde_json::{Value, json};

use super::{
    ENABLED, MOST, MOST_STEPS, Params, answer, check_on, number, refused, store, waits,
    work::{self, Asked},
};
use crate::{error::OpenSearchError, params, render, security::Caller, state::AppState};

const PROVISION: &str = "provision";
const REPROVISION: &str = "reprovision";
const FIELDS: &str = "update_fields";

/// What a request for a template can say in its query. All else fills in the template that is carried out.
const KNOWN: [&str; 8] = [
    "pretty",
    "validation",
    PROVISION,
    REPROVISION,
    FIELDS,
    "use_case",
    work::WAIT,
    "format",
];

/// What to do with a template besides keeping it.
struct Flags {
    provision: bool,
    reprovision: bool,
    /// Whether to change only the fields that the body has.
    fields: bool,
}

/// What the query of a request for a template asks for.
struct Wanted {
    pretty: bool,
    flags: Flags,
    /// Whether a template is refused that cannot be carried out.
    checked: bool,
    asked: Asked,
}

impl Wanted {
    fn read(query: &Params, caller: Option<Extension<Caller>>) -> Result<Self, Response> {
        let on = |name| Ok::<_, OpenSearchError>(params::boolean(query, name)?.unwrap_or(false));
        let mut wanted = Self {
            pretty: render::is_pretty(query)?,
            flags: Flags {
                provision: on(PROVISION)?,
                reprovision: on(REPROVISION)?,
                fields: on(FIELDS)?,
            },
            checked: params::last(query, "validation").is_none_or(|what| what == "all"),
            asked: Asked::new(caller, waits(query)?),
        };
        let others = query.iter().filter(|(name, _)| !is_known(name));
        wanted.asked.params = others.cloned().collect();
        Ok(wanted)
    }

    /// Refuses what does not go together; `id` is there when a template is changed.
    fn check(&self, id: Option<&str>, query: &Params) -> Result<(), Refusal> {
        let Flags {
            provision,
            reprovision,
            fields,
        } = self.flags;
        let has_case = params::last(query, "use_case").is_some();
        let wrong = if !provision && !self.asked.params.is_empty() {
            let known = KNOWN.join(", ");
            format!(
                "Only the parameters [{known}] are permitted unless the provision parameter is set to true."
            )
        } else if provision && fields {
            "You can not use both the provision and update_fields parameters in the same request."
                .into()
        } else if reprovision && id.is_none() {
            "You can not use the reprovision parameter to create a new template.".into()
        } else if reprovision && has_case {
            "You cannot use the reprovision and use_case parameters in the same request.".into()
        } else if self.asked.waits.is_some() && !(provision || reprovision) {
            "Request parameter 'wait_for_completion_timeout' is not allowed unless the 'provision' or \
             'reprovision' parameter is set to true."
                .into()
        } else {
            return Ok(());
        };
        Err(Refusal::bad(wrong))
    }
}

fn is_known(name: &str) -> bool {
    KNOWN.contains(&name) || matches!(name, "error_trace" | "filter_path" | "human")
}

/// The template that `body` has, or the one of the use case that `query` names, which `body` fills in.
fn template(query: &Params, body: &[u8]) -> Result<Template, Refusal> {
    let parsed = serde_json::from_slice::<Value>(body);
    match params::last(query, "use_case") {
        Some(name) => {
            let given = (!body.is_empty()).then(|| parsed.unwrap_or_default());
            edgewit_flow::cases::template(name, given.as_ref())
        }
        None => Template::parse(&parsed.map_err(|_| Refusal::content())?),
    }
}

/// Refuses a template that cannot be carried out.
fn check_template(state: &AppState, template: &Template, id: &str) -> Result<(), Refusal> {
    check::check(template, id, number(&state.node, MOST_STEPS))
}

/// Keeps a new template, and carries it out when it is `wanted`.
async fn created(
    state: &AppState,
    query: &Params,
    wanted: Wanted,
    body: &[u8],
) -> Result<(u16, Value), Refusal> {
    if !state.node.settings.is_on(ENABLED) {
        let reason = format!("This API is disabled. To enable it, set [{ENABLED}] to true.");
        return Err(Refusal::new(403, reason));
    }
    wanted.check(None, query)?;
    if wanted.flags.fields {
        // Of nothing that is there, no field can be changed.
        return Err(Refusal::bad("A template object requires a name."));
    }
    let template = template(query, body)?;
    if wanted.checked {
        check_template(state, &template, "null")?;
    }
    let id = id::generate().map_err(|err| Refusal::new(500, err.to_string()))?;
    let most = number(&state.node, MOST);
    let kept = id.clone();
    store::change(state, move |registry, now| {
        registry.create(&kept, template, most, now)
    })
    .await?;
    if wanted.flags.provision {
        return work::provisioned(state, &id, wanted.asked)
            .await
            .map(|body| (202, body));
    }
    Ok((201, json!({"workflow_id": id})))
}

/// Handles `POST /_plugins/_flow_framework/workflow`: keeps a template. With `provision=true` its steps are carried out.
///
/// # Errors
///
/// 400 for a template that cannot be carried out, unless `validation` is `none`, and what a step answers that fails while the
/// request waits.
#[utoipa::path(
    post,
    path = "/_plugins/_flow_framework/workflow",
    params(
        ("provision" = Option<bool>, Query, description = "Whether to carry the template out. Then all parameters that are not listed here fill in its `${{ }}`."),
        ("use_case" = Option<String>, Query, description = "A template that Edgewit brings. The body has what to change in it."),
        ("validation" = Option<String>, Query, description = "`all`, or `none` for a template that cannot be carried out yet."),
        ("wait_for_completion_timeout" = Option<String>, Query, description = "How long to wait for the steps, such as `30s`.")
    ),
    responses(
        (status = 201, description = "The `workflow_id`."),
        (status = 202, description = "The steps are carried out, or were when the request waited for them."),
        (status = 400, description = "It cannot be carried out.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let wanted = Wanted::read(&query, caller)?;
    let pretty = wanted.pretty;
    let done = created(&state, &query, wanted, &body).await;
    let (status, body) = done.map_err(|refusal| refused(&refusal, pretty))?;
    Ok(answer(status, &body, pretty))
}

/// Changes the template `id` as it is `wanted`.
async fn changed(
    state: &AppState,
    (id, query): (&str, &Params),
    wanted: Wanted,
    body: &[u8],
) -> Result<(u16, Value), Refusal> {
    check_on(&state.node)?;
    wanted.check(Some(id), query)?;
    let kept = id.to_owned();
    if wanted.flags.fields {
        let body: Value = serde_json::from_slice(body).map_err(|_| Refusal::content())?;
        store::change(state, move |registry, now| {
            registry.change(&kept, &body, now)
        })
        .await?;
        return Ok((201, json!({"workflow_id": id})));
    }
    let template = template(query, body)?;
    if wanted.checked {
        check_template(state, &template, id)?;
    }
    if wanted.flags.reprovision {
        let body = work::reprovisioned(state, id, template, wanted.asked).await?;
        return Ok((202, body));
    }
    store::change(state, move |registry, now| {
        registry.replace(&kept, template, now)
    })
    .await?;
    if wanted.flags.provision {
        let body = work::provisioned(state, id, wanted.asked).await?;
        return Ok((202, body));
    }
    Ok((201, json!({"workflow_id": id})))
}

/// Handles `PUT /_plugins/_flow_framework/workflow/{id}`: changes a template. With `reprovision=true` it is one that was carried
/// out, and what is new or different in it is done.
///
/// # Errors
///
/// 400 for a template that cannot be carried out or was already, 404 without it.
#[utoipa::path(
    put,
    path = "/_plugins/_flow_framework/workflow/{id}",
    params(
        ("id" = String, Path, description = "The workflow."),
        ("provision" = Option<bool>, Query, description = "Whether to carry the template out."),
        ("reprovision" = Option<bool>, Query, description = "Whether to do what is new in a template that was carried out."),
        ("update_fields" = Option<bool>, Query, description = "Whether to change only the fields in the body, such as `name`."),
        ("validation" = Option<String>, Query, description = "`all`, or `none` for a template that cannot be carried out yet."),
        ("wait_for_completion_timeout" = Option<String>, Query, description = "How long to wait for the steps, such as `30s`.")
    ),
    responses(
        (status = 201, description = "It was changed."),
        (status = 202, description = "Its steps are carried out, or were when the request waited for them."),
        (status = 400, description = "It cannot be changed like that."),
        (status = 404, description = "No such workflow.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let wanted = Wanted::read(&query, caller)?;
    let pretty = wanted.pretty;
    let done = changed(&state, (&id, &query), wanted, &body).await;
    let (status, body) = done.map_err(|refusal| refused(&refusal, pretty))?;
    Ok(answer(status, &body, pretty))
}

/// Answers a request that changes nothing with what `show` makes of the workflows.
pub(super) async fn shown(
    state: &AppState,
    uri: &Uri,
    (query, known): (&Params, &[&str]),
    show: impl FnOnce(&registry::Registry) -> Result<Value, Refusal>,
) -> Result<Response, Response> {
    params::check(uri, query, known)?;
    let pretty = render::is_pretty(query)?;
    let found = async {
        check_on(&state.node)?;
        show(&store::read(state).await?)
    };
    let found = found.await.map_err(|refusal| refused(&refusal, pretty))?;
    Ok(render::json(&found, pretty))
}

/// Handles `GET /_plugins/_flow_framework/workflow/{id}`: the template, without credentials.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_flow_framework/workflow/{id}",
    params(("id" = String, Path, description = "The workflow.")),
    responses(
        (status = 200, description = "Its template."),
        (status = 404, description = "No such workflow.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let show = |registry: &registry::Registry| registry.template(&id).map(Template::show);
    shown(&state, &uri, (&query, &[]), show).await
}

/// Handles `GET /_plugins/_flow_framework/workflow/{id}/_status`: how far the workflow is, and what it made.
///
/// # Errors
///
/// 404 without it.
#[utoipa::path(
    get,
    path = "/_plugins/_flow_framework/workflow/{id}/_status",
    params(
        ("id" = String, Path, description = "The workflow."),
        ("all" = Option<bool>, Query, description = "Whether to show the progress and the times as well.")
    ),
    responses(
        (status = 200, description = "Its state."),
        (status = 404, description = "No such workflow.")
    )
)]
pub async fn status(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let all = params::boolean(&query, "all")?.unwrap_or(false);
    let show = |registry: &registry::Registry| Ok(registry.state(&id)?.show(&id, all));
    shown(&state, &uri, (&query, &["all"]), show).await
}

/// Handles `GET /_plugins/_flow_framework/workflow/_steps`: the steps that a node can be.
///
/// # Errors
///
/// 400 for a step that there is not.
#[utoipa::path(
    get,
    path = "/_plugins/_flow_framework/workflow/_steps",
    params(("workflow_step" = Option<String>, Query, description = "Only these steps, separated by commas.")),
    responses(
        (status = 200, description = "What each step needs and brings."),
        (status = 400, description = "There is no such step.")
    )
)]
pub async fn steps(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let names = params::last(&query, "workflow_step");
    shown(&state, &uri, (&query, &["workflow_step"]), |_| {
        kinds::show(names)
    })
    .await
}

/// Handles `DELETE /_plugins/_flow_framework/workflow/{id}`: removes a template. What it made stays.
///
/// # Errors
///
/// 404 before there was any template.
#[utoipa::path(
    delete,
    path = "/_plugins/_flow_framework/workflow/{id}",
    params(
        ("id" = String, Path, description = "The workflow."),
        ("clear_status" = Option<bool>, Query, description = "Whether to forget what it made as well.")
    ),
    responses(
        (status = 200, description = "It is gone."),
        (status = 404, description = "There are no templates.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["clear_status"])?;
    let pretty = render::is_pretty(&query)?;
    let cleared = params::boolean(&query, "clear_status")?.unwrap_or(false);
    let removed = async {
        check_on(&state.node)?;
        store::change(&state, move |registry, _| registry.delete(&id, cleared)).await
    };
    let removed = removed.await.map_err(|refusal| refused(&refusal, pretty))?;
    Ok(render::json(&removed, pretty))
}

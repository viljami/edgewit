//! `do_not_fail_on_forbidden` (ADR 0362): a request that reads several indices goes on without those its user may not
//! read. As in OpenSearch it then names the permitted indices themselves, so an alias's filter no longer applies.

use std::{collections::BTreeSet, sync::Arc};

use axum::{extract::Request, http::Uri};
use edgewit_core::catalog::{Catalog, States, parts, with_hidden};
use edgewit_security::{Subject, action::Required, authc::OnForbidden, privileges::Privileges};

use super::{Layer, indices};
use crate::wildcards;

/// The actions that can leave indices out.
const READING: &[&str] = &[
    "indices:data/read/search",
    "indices:data/read/search/template",
    "indices:data/read/rank_eval",
    "indices:data/read/field_caps",
    "indices:data/read/point_in_time/create",
    "indices:admin/mappings/fields/get",
    "indices:admin/shards/search_shards",
    "indices:admin/resolve/index",
    "indices:monitor/settings/get",
    "indices:monitor/stats",
    "indices:admin/aliases/get",
    "indices:admin/aliases/exists",
];

/// Reaches no index, whichever states a request gives its wildcards.
const NOTHING: &str = "*,-*";

/// The indices whose aliases `GET /_cat/aliases` shows its user, when not all.
#[derive(Clone)]
pub struct Permitted(pub Arc<BTreeSet<String>>);

/// Changes `request`, which needs `required`, to read only what `subject` may, and answers what it needs then. `None`
/// when it cannot do with less.
pub(super) fn leave_out(
    layer: &Layer,
    subject: &Subject,
    required: &Required,
    request: &mut Request,
) -> Option<Required> {
    let [(action, expression)] = required.indices.as_slice() else {
        return None;
    };
    let uri = request.uri();
    let expression = by_default(action, uri, expression);
    let narrowed = narrowed(layer, subject, action, &expression)?;
    if uri.path().starts_with("/_cat/aliases") {
        let names = narrowed.split(',').map(str::to_owned).collect();
        request.extensions_mut().insert(Permitted(Arc::new(names)));
    } else {
        let uri = wildcards::on(uri, &narrowed)?;
        *request.uri_mut() = uri;
    }
    Some(Required {
        indices: vec![(action, narrowed)],
        ..required.clone()
    })
}

/// `expression` with wildcards that reach what those of a request to `uri` reach when it does not say.
fn by_default(action: &str, uri: &Uri, expression: &str) -> String {
    if indices::ALIASES.contains(&action) {
        with_hidden(expression)
    } else if States::of(expression).is_some()
        || uri.path().starts_with("/_cat/indices")
        || uri.path().starts_with("/_list/indices")
    {
        expression.to_owned()
    } else {
        States::OPEN.mark(expression)
    }
}

/// As [`narrowed`] for a search whose indices are not in its path.
pub(super) fn of(
    layer: &Layer,
    subject: &Subject,
    action: &str,
    expression: &str,
) -> Option<String> {
    let expression = match States::of(expression) {
        Some(_) => expression.to_owned(),
        None => States::OPEN.mark(expression),
    };
    narrowed(layer, subject, action, &expression)
}

/// The indices of `expression` that `subject` may run `action` on, as the configuration of `layer` allows it to leave
/// out the others. `None` when it does not.
fn narrowed(layer: &Layer, subject: &Subject, action: &str, expression: &str) -> Option<String> {
    let on_forbidden = layer.methods().authc.on_forbidden;
    if on_forbidden == OnForbidden::Refuse || !READING.contains(&action) {
        return None;
    }
    let kept = permitted(
        layer.engine.catalog(),
        &subject.privileges,
        action,
        expression,
    );
    match on_forbidden {
        OnForbidden::LeaveOutAll => Some(kept.unwrap_or_else(|| NOTHING.to_owned())),
        OnForbidden::LeaveOut | OnForbidden::Refuse => kept,
    }
}

/// The indices of `expression` that `privileges` allow `action` on; `None` when it names some, but none of those. The
/// indices of remote clusters stay: they check them.
fn permitted(
    catalog: &Catalog,
    privileges: &Privileges,
    action: &str,
    expression: &str,
) -> Option<String> {
    let (remote, local): (Vec<&str>, Vec<&str>) = expression
        .split(',')
        .partition(|part| indices::remote(action, part));
    let local = local.join(",");
    let reached = catalog
        .known(&local)
        .and_then(|known| catalog.resolve(&known).ok())
        .unwrap_or_default();
    let of_wildcards = parts(&local).all(|part| part.excluded || part.text.contains('*'));
    if reached.is_empty() && remote.is_empty() && of_wildcards {
        return Some(NOTHING.to_owned());
    }
    let allowed = reached
        .iter()
        .map(String::as_str)
        .filter(|name| indices::allows(catalog, privileges, action, name));
    let kept: Vec<&str> = allowed.chain(remote).collect();
    (!kept.is_empty()).then(|| kept.join(","))
}

#[cfg(test)]
mod tests;

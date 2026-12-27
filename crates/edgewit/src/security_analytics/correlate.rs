//! What happens to new findings of a detector: each correlation rule looks which others they belong together with
//! (ADR 0424).

use std::collections::{BTreeMap, HashSet};

use axum::http::Method;
use edgewit_alerting::documents::finding::Finding;
use edgewit_siem::correlation::{Found, Pair, Rule, Side, candidates, pairs};
use serde_json::Value;

use crate::{
    alerting::{
        kept::{Lines, OF_DETECTORS, find_findings},
        run::On,
        store::{self, Stored},
    },
    indices::blocking,
    internal::{Failed, as_user, send_with},
    security::audit::now_millis,
    sm_jobs::encode,
};

/// Keeps which findings the new ones belong together with. A rule that fails, such as one whose index is gone, is only
/// logged: the findings themselves are kept.
pub async fn run(on: On<'_>, findings: &[Finding]) {
    let new: Vec<Found> = findings
        .iter()
        .filter_map(|finding| Found::read(&finding.body))
        .collect();
    if new.is_empty() {
        return;
    }
    let data = on.node.data_dir.clone();
    let Ok(kept) = blocking(move || Ok(store::load(&data)?)).await else {
        tracing::warn!("security analytics: cannot read {}", store::FILE);
        return;
    };
    let mut found: BTreeMap<String, Pair> = BTreeMap::new();
    for (id, stored) in &kept.correlations {
        match apply(on, (id, stored), &new).await {
            Ok(pairs) => {
                for pair in pairs {
                    let rules = pair.rules.clone();
                    let known = found.entry(pair.id()).or_insert(pair);
                    known.rules.extend(rules);
                }
            }
            Err(failed) => tracing::warn!(
                "security analytics: the correlation rule [{id}] did not run: {}",
                failed.reason
            ),
        }
    }
    let mut lines = Lines::on(on.shelf);
    lines.pairs(found.values(), now_millis());
    if let Err(failed) = lines.write(on.api, on.engine).await {
        tracing::warn!(
            "security analytics: cannot keep which findings belong together: {}",
            failed.reason
        );
    }
}

/// The pairs that a rule makes of the findings `new` and those before. It searches as the user who wrote it.
async fn apply(
    on: On<'_>,
    (id, stored): (&str, &Stored),
    new: &[Found],
) -> Result<Vec<Pair>, Failed> {
    let rule = Rule::parse(&stored.monitor).map_err(|refusal| Failed {
        status: refusal.status,
        reason: refusal.reason,
    })?;
    let Some(body) = candidates(&rule, new) else {
        return Ok(Vec::new());
    };
    let answer = find_findings(on.api, &OF_DETECTORS, &body).await?;
    let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
    let near: Vec<Found> = hits
        .filter_map(|hit| Found::read(&hit["_source"]))
        .collect();
    let mut sides = Vec::with_capacity(rule.queries.len());
    for query in &rule.queries {
        let of_type = near.iter().filter(|found| found.log_type == query.category);
        let ids: Vec<&str> = of_type.map(|found| found.place.1.as_str()).collect();
        let answer = if ids.is_empty() {
            Value::Null
        } else {
            let (api, extensions) = as_user(on.node, on.api, stored.user.as_ref(), "rule")?;
            let path = format!("/{}/_search?ignore_unavailable=true", encode(&query.index));
            let body = query.search(&ids);
            send_with(api, Method::POST, &path, Some(&body), extensions).await?
        };
        sides.push(Side::read(query, &answer));
    }
    let new: HashSet<&str> = new.iter().map(|found| found.id.as_str()).collect();
    Ok(pairs((id, &rule), &near, |id| new.contains(id), &sides))
}

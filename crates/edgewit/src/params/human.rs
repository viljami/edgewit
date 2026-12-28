//! OpenSearch's `human` parameter, accepted on every route: the answers with sizes and times in them say each beside
//! its raw number as a person reads it, `"size": "1.2kb"` beside `"size_in_bytes": 1234` (ADR 0419).
//!
//! The layer takes the parameter off the request, so handlers and the nodes a request is forwarded to never see it,
//! and completes the JSON response on the way out.

use axum::{
    Router,
    extract::Request,
    http::Method,
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{date_render, units};
use serde_json::{Map, Value};

use super::{boolean, pairs, without};
use crate::{bulk::stream::is_stream, filter_path::rewritten};

const NAME: &str = "human";

/// The numbers whose readable form has a name of its own.
const NAMED: [(&str, &str); 4] = [
    ("active_shards_percent_as_number", "active_shards_percent"),
    ("fixed_bit_set_memory_in_bytes", "fixed_bit_set"),
    ("total_bytes_received", "total_received_size"),
    ("total_bytes_sent", "total_sent_size"),
];

/// The endings of the other numbers, longest first; the readable form has the name without it.
const ENDINGS: [&str; 6] = [
    "_in_bytes",
    "_in_millis",
    "_in_nanos",
    "_millis",
    "_bytes",
    "_ns",
];

/// The parts of an answer whose numbers OpenSearch leaves alone.
const LEFT_ALONE: [&str; 4] = ["io_stats", "native_memory", "overall", "resource_stats"];

/// The numbers that are points in time.
const DATES: [&str; 3] = [
    "delete_date_in_millis",
    "start_time_in_millis",
    "stop_time_in_millis",
];

/// The throttle times of a recovery, which OpenSearch writes as `-1` until there are any.
const NONE_YET: [&str; 2] = [
    "source_throttle_time_in_millis",
    "target_throttle_time_in_millis",
];

/// What of an answer has a readable form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Readable {
    /// Every size and time.
    Numbers,
    /// The date and the versions among the settings of each index.
    Settings,
}

/// `router` with `human` applied to every response.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(read))
}

async fn read(mut request: Request, next: Next) -> Response {
    let query = pairs(request.uri());
    let human = match boolean(&query, NAME) {
        Ok(None) => return next.run(request).await,
        Ok(Some(human)) => human,
        Err(refused) => return refused.into_response(),
    };
    let path = request.uri().path();
    let readable = if human && !is_stream(path) {
        readable(request.method(), path)
    } else {
        None
    };
    let pretty = boolean(&query, "pretty").ok().flatten() == Some(true);
    if let Some(uri) = without(request.uri(), &[NAME]) {
        *request.uri_mut() = uri;
    }
    let response = next.run(request).await;
    match readable {
        Some(readable) if response.status().is_success() => {
            rewritten(response, pretty, |answer| {
                let mut answer = answer.clone();
                match readable {
                    Readable::Numbers => numbers(&mut answer),
                    Readable::Settings => settings(&mut answer),
                }
                Some(answer)
            })
            .await
        }
        _ => response,
    }
}

/// What the answer to a request has to read, by its path.
fn readable(method: &Method, path: &str) -> Option<Readable> {
    let segments: Vec<&str> = path.trim_matches('/').split('/').collect();
    let of_indices = |name: &str| match name {
        "_delete_by_query" | "_recovery" | "_segments" | "_stats" | "_update_by_query"
        | "_upgrade" => Some(Readable::Numbers),
        "_settings" if method == Method::GET => Some(Readable::Settings),
        _ => None,
    };
    match segments.as_slice() {
        [""] => None,
        ["_cluster", "health" | "stats", ..]
        | ["_data_stream", .., "_stats"]
        | ["_nodes" | "_reindex" | "_tasks", ..] => Some(Readable::Numbers),
        [index] if !index.starts_with('_') || *index == "_all" => {
            (method == Method::GET).then_some(Readable::Settings)
        }
        [name, ..] if name.starts_with('_') && *name != "_all" => of_indices(name),
        [_, name, ..] => of_indices(name),
        _ => None,
    }
}

/// Adds the readable form of each size and time in `answer`.
fn numbers(answer: &mut Value) {
    match answer {
        Value::Array(parts) => parts.iter_mut().for_each(numbers),
        Value::Object(parts) => {
            let readable: Vec<(String, String)> = parts
                .iter()
                .filter_map(|(name, value)| Some((called(name)?.to_owned(), shown(name, value)?)))
                .collect();
            for (name, part) in parts.iter_mut() {
                if !LEFT_ALONE.contains(&name.as_str()) {
                    numbers(part);
                }
            }
            for (name, text) in readable {
                parts.insert(name, text.into());
            }
        }
        _ => {}
    }
}

/// The name of the readable form of the number `name`.
fn called(name: &str) -> Option<&str> {
    let named = NAMED.iter().find(|(number, _)| *number == name);
    named.map(|(_, readable)| *readable).or_else(|| {
        ENDINGS
            .iter()
            .find_map(|ending| name.strip_suffix(ending))
            .filter(|rest| !rest.is_empty())
    })
}

/// The readable form of `value`, which `name` says the unit of.
fn shown(name: &str, value: &Value) -> Option<String> {
    if name.ends_with("_as_number") {
        return Some(percent(value.as_f64()?));
    }
    let number = value.as_i64()?;
    let Ok(positive) = u64::try_from(number) else {
        return Some(number.to_string());
    };
    Some(if name.contains("bytes") {
        units::bytes_text(positive)
    } else if DATES.contains(&name) {
        date(number)
    } else if NONE_YET.contains(&name) && number == 0 {
        "-1".to_owned()
    } else if name.ends_with("_in_nanos") || name.ends_with("_ns") {
        units::nanos_text(positive)
    } else {
        units::nanos_text(positive.saturating_mul(1_000_000))
    })
}

/// A share with one decimal, which is left out when it is 0; the rest is cut off, as in Java.
fn percent(share: f64) -> String {
    let text = share.to_string();
    let (whole, decimals) = text.split_once('.').unwrap_or((&text, ""));
    match decimals.chars().next() {
        None | Some('0') => format!("{whole}%"),
        Some(tenth) => format!("{whole}.{tenth}%"),
    }
}

/// Adds the readable form of the date and the versions in the settings of each index of `answer`.
fn settings(answer: &mut Value) {
    let indices = answer.as_object_mut().into_iter().flatten();
    for settings in indices.filter_map(|(_, index)| index.get_mut("settings")) {
        if let Some(flat) = settings.as_object_mut() {
            described(flat, "index.creation_date", date);
            for name in ["index.version.created", "index.version.upgraded"] {
                described(flat, name, version);
            }
        }
        let Some(index) = settings.get_mut("index").and_then(Value::as_object_mut) else {
            continue;
        };
        described(index, "creation_date", date);
        if let Some(versions) = index.get_mut("version").and_then(Value::as_object_mut) {
            for name in ["created", "upgraded"] {
                described(versions, name, version);
            }
        }
    }
}

/// Adds what `text` makes of the setting `name`, where `settings` has it.
fn described(settings: &mut Map<String, Value>, name: &str, text: fn(i64) -> String) {
    let value = settings.get(name).and_then(Value::as_str);
    if let Some(number) = value.and_then(|value| value.parse().ok()) {
        settings.insert(format!("{name}_string"), text(number).into());
    }
}

fn date(millis: i64) -> String {
    date_render::render("strict_date_time", millis)
}

/// The version that OpenSearch writes as `id`: two digits each for the minor version, the patch and the build, behind
/// a bit that tells its versions from Elasticsearch's.
fn version(id: i64) -> String {
    let id = id & !0x0800_0000;
    format!(
        "{}.{}.{}",
        id / 1_000_000,
        id / 10_000 % 100,
        id / 100 % 100
    )
}

#[cfg(test)]
mod tests;

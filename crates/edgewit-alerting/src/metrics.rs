//! What a cluster metrics monitor looks at: one of the APIs about the cluster itself, or about other clusters (ADR 0464).

use serde_json::{Value, json};

use crate::{
    Refusal,
    fields::{Fields, list, text},
};

/// One of the APIs.
#[derive(Debug, PartialEq, Eq)]
struct Api {
    name: &'static str,
    path: &'static str,
    /// What a path starts with that means this API.
    start: &'static str,
    params: Params,
    /// The rows of a `_cat` API are below this name.
    rows: Option<&'static str>,
}

/// Whether there is more after the path, such as the names of indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Params {
    Never,
    Maybe,
    Always,
}

const fn api(name: &'static str, path: &'static str, params: Params) -> Api {
    Api {
        name,
        path,
        start: path,
        params,
        rows: None,
    }
}

/// OpenSearch takes the last one that fits.
static APIS: [Api; 10] = [
    Api {
        rows: Some("indices"),
        ..api("CAT_INDICES", "/_cat/indices", Params::Maybe)
    },
    api("CAT_PENDING_TASKS", "/_cat/pending_tasks", Params::Never),
    api("CAT_RECOVERY", "/_cat/recovery", Params::Maybe),
    Api {
        rows: Some("shards"),
        ..api("CAT_SHARDS", "/_cat/shards", Params::Maybe)
    },
    api("CAT_SNAPSHOTS", "/_cat/snapshots", Params::Always),
    api("CAT_TASKS", "/_cat/tasks", Params::Never),
    api("CLUSTER_HEALTH", "/_cluster/health", Params::Maybe),
    api("CLUSTER_SETTINGS", "/_cluster/settings", Params::Never),
    api("CLUSTER_STATS", "/_cluster/stats", Params::Maybe),
    Api {
        start: "/_nodes",
        ..api("NODES_STATS", "/_nodes/stats", Params::Never)
    },
];

/// Signs that the parameters may not have.
const ILLEGAL: [char; 10] = [':', '"', '+', '\\', '|', '?', '#', '>', '<', ' '];

/// The start of a URL that is made from a path.
const NODE: &str = "http://localhost:9200";

/// What the monitor looks at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metrics {
    api: &'static Api,
    path: String,
    params: String,
    url: String,
    /// The clusters whose answers it wants; without any, that of its own.
    pub clusters: Vec<String>,
}

impl Metrics {
    /// Reads the `uri` input of a monitor.
    ///
    /// # Errors
    ///
    /// It names no API that a monitor can look at, or names it in two ways.
    pub(crate) fn parse(uri: &Fields) -> Result<Self, Refusal> {
        let given = |name| text(uri, name).map(Option::unwrap_or_default);
        let (mut path, mut params, mut url) =
            (given("path")?, given("path_params")?, given("url")?);
        if path.is_empty() && url.is_empty() {
            return Err(Refusal::bad(
                "The uri.api_type field, uri.path field, or uri.uri field must be defined.",
            ));
        }
        let of_path = format!("{NODE}{}{}", below(&path), below(&params));
        if url.is_empty() {
            url.clone_from(&of_path);
        }
        let place = Place::of(&url).ok_or_else(|| {
            Refusal::bad(
                "Invalid URI constructed from the path and path_params inputs, or the url input.",
            )
        })?;
        if !path.is_empty() && url != of_path {
            return Err(Refusal::bad(
                "The provided URL and URI fields form different URLs.",
            ));
        }
        if !place.host.eq_ignore_ascii_case("localhost") {
            return Err(Refusal::bad("Only host 'localhost' is supported."));
        }
        if place.port != Some("9200") {
            return Err(Refusal::bad("Only port '9200' is supported."));
        }
        let clusters = clusters(uri)?;
        let api: &'static Api = APIS
            .iter()
            .rev()
            .find(|api| place.path.starts_with(api.start))
            .ok_or_else(|| {
                Refusal::bad("The API could not be determined from the provided URI.")
            })?;
        if params.is_empty() {
            let rest = place.path.strip_prefix(api.path);
            let rest = rest.or_else(|| place.path.strip_prefix(api.start));
            params = api.check(rest.unwrap_or_default()).map_err(Refusal::bad)?;
        }
        if path.is_empty() {
            api.path.clone_into(&mut path);
            // Without the query, which nobody asks for: OpenSearch cannot read such a monitor again.
            url = format!("{NODE}{path}{}", below(&params));
        }
        Ok(Self {
            api,
            path,
            params,
            url,
            clusters,
        })
    }

    /// Whether it wants the answer of another cluster than the one named `local`.
    #[must_use]
    pub fn asks_others(&self, local: &str) -> bool {
        self.clusters.iter().any(|name| name != local)
    }

    /// The path to ask for.
    ///
    /// # Errors
    ///
    /// The API does not take the parameters. OpenSearch says so when the monitor runs, too.
    pub fn request(&self) -> Result<String, String> {
        let params = self.api.check(&self.params)?;
        let below = |path: &str| format!("{path}{}", below(&params));
        Ok(match self.api.name {
            "CAT_INDICES" | "CAT_SHARDS" => format!("{}?format=json&h=*", below(self.api.path)),
            "CAT_PENDING_TASKS" => "/_cluster/pending_tasks".to_owned(),
            "CAT_RECOVERY" if params.is_empty() => "/_recovery".to_owned(),
            "CAT_RECOVERY" => format!("/{params}/_recovery"),
            "CAT_SNAPSHOTS" => format!("/_snapshot/{params}/_all"),
            "CAT_TASKS" => "/_tasks?group_by=none".to_owned(),
            "CLUSTER_STATS" if !params.is_empty() => format!("/_cluster/stats/nodes/{params}"),
            _ => below(self.api.path),
        })
    }

    /// What triggers see of an `answer`: the rows of a `_cat` API have a name.
    #[must_use]
    pub fn result(&self, answer: Value) -> Value {
        let Some(name) = self.api.rows else {
            return answer;
        };
        let mut rows = answer;
        for row in rows.as_array_mut().into_iter().flatten() {
            if let Some(kind) = row.as_object_mut().and_then(|row| row.remove("prirep")) {
                row["primaryOrReplica"] = kind;
            }
        }
        json!({name: rows})
    }

    /// Whether an answer without the index that it names is one without rows, as in OpenSearch.
    #[must_use]
    pub fn may_be_missing(&self) -> bool {
        self.api.name == "CAT_INDICES"
    }

    pub(crate) fn render(&self) -> Value {
        json!({"uri": {
            "api_type": self.api.name,
            "path": self.path,
            "path_params": self.params,
            "url": self.url,
            "clusters": self.clusters,
        }})
    }
}

impl Api {
    /// The parameters `given`, without slashes around them.
    fn check(&self, given: &str) -> Result<String, String> {
        let params = given.trim_matches('/');
        if params.contains(ILLEGAL) {
            let signs: Vec<String> = ILLEGAL.iter().map(char::to_string).collect();
            return Err(format!(
                "The provided path parameters contain invalid characters or spaces. Please omit: {}",
                signs.join(" ")
            ));
        }
        match self.params {
            Params::Always if params.is_empty() => {
                Err("The API requires path parameters.".to_owned())
            }
            Params::Never if !params.is_empty() => {
                Err("The API does not use path parameters.".to_owned())
            }
            _ => Ok(params.to_owned()),
        }
    }
}

/// `part` of a path, with a slash before it unless it is empty.
fn below(part: &str) -> String {
    let slash = if part.starts_with('/') || part.is_empty() {
        ""
    } else {
        "/"
    };
    format!("{slash}{part}")
}

/// The parts of a URL.
struct Place<'a> {
    host: &'a str,
    port: Option<&'a str>,
    path: &'a str,
}

impl<'a> Place<'a> {
    /// Those of `url`, if it can be one.
    fn of(url: &'a str) -> Option<Self> {
        let (scheme, rest) = url.split_once("://")?;
        if !matches!(scheme, "http" | "https") {
            return None;
        }
        let rest = rest.split(['?', '#']).next()?;
        let (at, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let (host, port) = at
            .split_once(':')
            .map_or((at, None), |(host, port)| (host, Some(port)));
        (!host.is_empty() && !path.contains("//")).then_some(Self { host, port, path })
    }
}

/// The names of clusters that the input has.
fn clusters(uri: &Fields) -> Result<Vec<String>, Refusal> {
    let names = list(uri, "clusters")?.iter().map(|name| {
        let name = match name {
            Value::String(name) => name.clone(),
            other => other.to_string(),
        };
        let is_name = !name.is_empty()
            && !name.starts_with(['_', '-', '+'])
            && !name.contains("..")
            && !name.contains([' ', '"', '*', '\\', '<', '|', ',', '>', '/', '?', '#']);
        is_name
            .then_some(name)
            .ok_or_else(|| Refusal::bad("Cluster names are not valid."))
    });
    names.collect()
}

/// Whether a request for `path` is one that monitors, or people who write one, make.
#[must_use]
pub fn is_asked(path: &str) -> bool {
    let of_monitors = [
        "/_cat/indices",
        "/_cat/shards",
        "/_cluster/",
        "/_resolve/index/",
        "/_snapshot/",
        "/_tasks",
    ];
    let path = path.split('?').next().unwrap_or_default();
    !path.contains("..")
        && (of_monitors.iter().any(|start| path.starts_with(start))
            || path == "/_nodes/stats"
            || path.ends_with("/_recovery")
            || path.ends_with("/_mapping"))
}

#[cfg(test)]
mod tests;

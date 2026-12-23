//! The bodies of pipeline aggregations, with the errors of OpenSearch's two ways to read them: `parsing_exception` for
//! those it reads token by token, `x_content_parse_exception` for those it has an object parser for.

use super::{Kind, Model, Pipeline, Sibling};
use crate::{
    aggs::{
        body::{invalid, text, unit_millis, unknown, whole},
        decimal::Decimal,
        request::AggKind,
        script,
    },
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind as Json, Node},
};

/// What a body gives to every pipeline, as it is read.
#[derive(Default)]
struct Common {
    paths: Vec<(String, String)>,
    insert_zeros: bool,
    format: Option<Decimal>,
}

impl Common {
    fn pipeline(self, kind: Kind) -> Pipeline {
        Pipeline {
            kind,
            paths: self.paths,
            insert_zeros: self.insert_zeros,
            format: self.format,
        }
    }
}

/// The pipeline aggregation `name` of type `kind`, or `None` when `kind` is not one.
///
/// # Errors
///
/// OpenSearch's parse errors, and Edgewit's 400 for the options it does not have.
pub fn parse(kind: &str, name: &str, node: &Node) -> Result<Option<AggKind>, IndexError> {
    let read = match kind {
        "min_bucket"
        | "max_bucket"
        | "avg_bucket"
        | "sum_bucket"
        | "stats_bucket"
        | "extended_stats_bucket"
        | "percentiles_bucket" => sibling,
        "derivative" => derivative,
        "serial_diff" => serial_diff,
        "cumulative_sum" => cumulative_sum,
        "moving_avg" => moving_avg,
        "moving_fn" => moving_fn,
        "bucket_script" => bucket_script,
        "bucket_selector" => bucket_selector,
        "bucket_sort" => sort::bucket_sort,
        _ => return Ok(None),
    };
    let Some(fields) = node.fields() else {
        return Err(IndexError::parsing(
            format!(
                "Expected [START_OBJECT] under [{kind}], but got a [{}] in [{name}]",
                node.token()
            ),
            node.pos,
        ));
    };
    let body = Body {
        kind,
        name,
        node,
        fields,
    };
    Ok(Some(AggKind::Pipeline(Box::new(read(&body)?))))
}

struct Body<'a> {
    kind: &'a str,
    name: &'a str,
    node: &'a Node,
    fields: &'a [Field],
}

impl Body<'_> {
    /// Reads `buckets_path` (the first of several), `format` or `gap_policy` from `field`, if it is one of them.
    fn common(&self, common: &mut Common, field: &Field) -> Result<bool, IndexError> {
        match (field.name.as_str(), &field.value.kind) {
            ("buckets_path", Json::String(path)) => {
                common.paths = vec![("_value".to_owned(), path.clone())];
            }
            ("buckets_path", Json::Array(items)) => {
                let first = items.iter().find_map(Node::as_str);
                let first = first.ok_or_else(|| invalid(self.kind, field))?;
                common.paths = vec![("_value".to_owned(), first.to_owned())];
            }
            ("format", Json::String(pattern)) => common.format = Some(Decimal::parse(pattern)?),
            ("gap_policy", Json::String(_)) => common.insert_zeros = gap_policy(field)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// [`Body::common`] for a type with an object parser, which wraps the errors of a field.
    fn wrapped(&self, common: &mut Common, field: &Field) -> Result<(), IndexError> {
        let read = self.common(common, field).map_err(|err| {
            if err.kind != ErrorKind::ParsingException {
                return err;
            }
            let what = format!("failed to parse field [{}]", field.name);
            IndexError::x_content(field.value.pos, self.kind, &what, Some(err))
        });
        let is_common = matches!(
            field.name.as_str(),
            "buckets_path" | "format" | "gap_policy"
        );
        match read? {
            true => Ok(()),
            false if is_common => Err(invalid(self.kind, field)),
            false => Err(unknown(self.kind, field)),
        }
    }

    /// `buckets_path` of a script: a path, a list of them (`_value0`, `_value1`…) or paths by name.
    fn script_paths(&self, common: &mut Common, field: &Field) -> Result<(), IndexError> {
        let path = |node: &Node| node.as_str().map(str::to_owned);
        let paths = match &field.value.kind {
            Json::String(path) => Some(vec![("_value".to_owned(), path.clone())]),
            Json::Array(items) => items
                .iter()
                .enumerate()
                .map(|(at, item)| Some((format!("_value{at}"), path(item)?)))
                .collect(),
            Json::Object(vars) => vars
                .iter()
                .map(|var| Some((var.name.clone(), path(&var.value)?)))
                .collect(),
            _ => None,
        };
        common.paths = paths.ok_or_else(|| invalid(self.kind, field))?;
        Ok(())
    }

    fn unknown_key(&self, field: &Field) -> IndexError {
        let token = field.value.token();
        let reason = match &field.value.kind {
            Json::String(_) | Json::Array(_) => format!(
                "Unknown key for a {token} in [{}]: [{}].",
                self.name, field.name
            ),
            _ => format!("Unexpected token {token} in [{}].", self.name),
        };
        IndexError::parsing(reason, field.value.pos)
    }

    /// The error of a type read token by token without `field`; `label` is what it calls itself.
    fn missing(&self, field: &str, label: &str) -> IndexError {
        IndexError::parsing(
            format!(
                "Missing required field [{field}] for {label}aggregation [{}]",
                self.name
            ),
            self.node.end,
        )
    }

    /// The field `name`, which a type with an object parser requires.
    fn required(&self, name: &str) -> Result<&Field, IndexError> {
        let found = self.fields.iter().find(|field| field.name == name);
        found.ok_or_else(|| IndexError::illegal_argument(format!("Required [{name}]")))
    }
}

fn gap_policy(field: &Field) -> Result<bool, IndexError> {
    match field.value.as_str().unwrap_or_default() {
        "skip" => Ok(false),
        "insert_zeros" => Ok(true),
        other => Err(IndexError::parsing(
            format!("Invalid gap policy: [{other}], accepted values: [insert_zeros, skip]"),
            field.value.pos,
        )),
    }
}

fn sibling(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    let mut sigma = 2.0;
    let mut percents = vec![1.0, 5.0, 25.0, 50.0, 75.0, 95.0, 99.0];
    let mut keyed = true;
    for field in body.fields {
        match (body.kind, field.name.as_str(), &field.value.kind) {
            ("extended_stats_bucket", "sigma", Json::Number(number)) => {
                sigma = number.as_f64().unwrap_or(f64::NAN);
            }
            ("percentiles_bucket", "keyed", Json::Bool(value)) => keyed = *value,
            ("percentiles_bucket", "percents", Json::Array(items)) => {
                let read = |item: &Node| match &item.kind {
                    Json::Number(number) => number.as_f64(),
                    Json::String(text) => text.trim().parse().ok(),
                    _ => None,
                };
                percents = items
                    .iter()
                    .map(read)
                    .collect::<Option<_>>()
                    .ok_or_else(|| invalid(body.kind, field))?;
            }
            _ => {
                if !body.common(&mut common, field)? {
                    return Err(IndexError::parsing(
                        format!(
                            "Unexpected token {} [{}] in [{}]",
                            field.value.token(),
                            field.name,
                            body.name
                        ),
                        field.value.pos,
                    ));
                }
            }
        }
    }
    if common.paths.is_empty() {
        return Err(body.missing("buckets_path", ""));
    }
    if sigma < 0.0 {
        return Err(IndexError::illegal_argument(
            "sigma must be a non-negative double",
        ));
    }
    if percents.iter().any(|p| !(0.0..=100.0).contains(p)) {
        return Err(IndexError::illegal_argument(
            "percents must only contain non-null doubles from 0.0-100.0 inclusive",
        ));
    }
    Ok(common.pipeline(Kind::Sibling(match body.kind {
        "min_bucket" => Sibling::Min,
        "max_bucket" => Sibling::Max,
        "avg_bucket" => Sibling::Avg,
        "sum_bucket" => Sibling::Sum,
        "stats_bucket" => Sibling::Stats,
        "extended_stats_bucket" => Sibling::ExtendedStats { sigma },
        _ => Sibling::Percentiles { percents, keyed },
    })))
}

fn derivative(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    let mut unit = None;
    for field in body.fields {
        if field.name == "unit" {
            let span = text(body.kind, field)?;
            unit = Some(unit_millis(&span).ok_or_else(|| invalid(body.kind, field))?);
        } else if !body.common(&mut common, field)? {
            return Err(body.unknown_key(field));
        }
    }
    if common.paths.is_empty() {
        return Err(body.missing("buckets_path", "derivative "));
    }
    Ok(common.pipeline(Kind::Derivative { unit }))
}

fn serial_diff(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    let mut lag = 1;
    for field in body.fields {
        match (field.name.as_str(), &field.value.kind) {
            ("lag", Json::Number(number)) => {
                let whole = number.as_i64().filter(|lag| *lag > 0);
                let whole = whole.ok_or_else(|| {
                    IndexError::parsing(
                        format!(
                            "Lag must be a positive, non-zero integer.  Value supplied was{number} in [{}]: [lag].",
                            body.name
                        ),
                        field.value.pos,
                    )
                })?;
                lag = usize::try_from(whole).unwrap_or(usize::MAX);
            }
            (name, Json::Number(_)) => {
                return Err(IndexError::parsing(
                    format!(
                        "Unknown key for a VALUE_NUMBER in [{}]: [{name}].",
                        body.name
                    ),
                    field.value.pos,
                ));
            }
            _ => {
                if !body.common(&mut common, field)? {
                    return Err(body.unknown_key(field));
                }
            }
        }
    }
    if common.paths.is_empty() {
        return Err(body.missing("buckets_path", "derivative "));
    }
    Ok(common.pipeline(Kind::SerialDiff { lag }))
}

fn cumulative_sum(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    for field in body.fields {
        if field.name == "gap_policy" {
            return Err(unknown(body.kind, field));
        }
        body.wrapped(&mut common, field)?;
    }
    body.required("buckets_path")?;
    Ok(common.pipeline(Kind::CumulativeSum))
}

fn moving_avg(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    let mut window = 5;
    let mut model = ("simple", body.node.pos);
    let mut alpha = 0.3;
    for field in body.fields {
        match (field.name.as_str(), &field.value.kind) {
            // OpenSearch refuses a text, which Grafana's data source sends.
            ("window", Json::String(number)) if number.parse::<usize>().is_ok_and(|n| n > 0) => {
                window = number.parse().unwrap_or(window);
            }
            ("window", Json::Number(number)) => {
                let read = number.as_u64().and_then(|n| usize::try_from(n).ok());
                window = read.filter(|window| *window > 0).ok_or_else(|| {
                    IndexError::parsing(
                        format!(
                            "[window] value must be a positive, non-zero integer.  Value supplied was [{number}] in \
                             [{}].",
                            body.name
                        ),
                        field.value.pos,
                    )
                })?;
            }
            ("model", Json::String(name)) => model = (name, field.value.pos),
            ("settings", Json::Object(settings)) => {
                for setting in settings {
                    match setting.name.as_str() {
                        "alpha" => alpha = crate::aggs::body::number(body.kind, setting)?,
                        _ => return Err(unknown(body.kind, setting)),
                    }
                }
            }
            ("minimize" | "predict", _) => {
                return Err(IndexError::illegal_argument(format!(
                    "[{}] of [moving_avg] is not supported by Edgewit",
                    field.name
                )));
            }
            (name, Json::Number(_)) => {
                return Err(IndexError::parsing(
                    format!(
                        "Unknown key for a VALUE_NUMBER in [{}]: [{name}].",
                        body.name
                    ),
                    field.value.pos,
                ));
            }
            _ => {
                if !body.common(&mut common, field)? {
                    return Err(body.unknown_key(field));
                }
            }
        }
    }
    if common.paths.is_empty() {
        return Err(body.missing("buckets_path", "movingAvg "));
    }
    let model = match model {
        ("simple", _) => Model::Simple,
        ("linear", _) => Model::Linear,
        ("ewma", _) => Model::Ewma { alpha },
        (other @ ("holt" | "holt_winters"), _) => {
            return Err(IndexError::illegal_argument(format!(
                "the moving_avg model [{other}] is not supported by Edgewit"
            )));
        }
        (other, pos) => {
            let reason = format!("no [moving_avg_model] registered for [{other}]");
            return Err(IndexError::parsing(reason, pos));
        }
    };
    Ok(common.pipeline(Kind::MovingAvg { model, window }))
}

fn moving_fn(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    let mut shift = 0;
    for field in body.fields {
        match field.name.as_str() {
            "script" | "window" => {}
            "shift" => {
                shift = match &field.value.kind {
                    Json::Number(value) => value.as_i64(),
                    Json::String(value) => value.trim().parse().ok(),
                    _ => None,
                }
                .ok_or_else(|| invalid(body.kind, field))?;
            }
            _ => body.wrapped(&mut common, field)?,
        }
    }
    body.required("buckets_path")?;
    let script = script::parse(body.kind, &body.required("script")?.value)?;
    let window = whole(body.kind, body.required("window")?, 0)?;
    if window == 0 {
        return Err(IndexError::illegal_argument(
            "[window] must be a positive, non-zero integer.",
        ));
    }
    Ok(common.pipeline(Kind::MovingFn {
        script,
        window: usize::try_from(window).unwrap_or(usize::MAX),
        shift,
    }))
}

fn bucket_script(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    for field in body.fields {
        match field.name.as_str() {
            "script" => {}
            "buckets_path" => body.script_paths(&mut common, field)?,
            _ => body.wrapped(&mut common, field)?,
        }
    }
    body.required("buckets_path")?;
    let script = script::parse(body.kind, &body.required("script")?.value)?;
    Ok(common.pipeline(Kind::BucketScript(script)))
}

fn bucket_selector(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    let mut script = None;
    let mut has_paths = false;
    for field in body.fields {
        match (field.name.as_str(), &field.value.kind) {
            ("script", Json::String(_) | Json::Object(_)) => script = Some(&field.value),
            ("buckets_path", Json::String(_) | Json::Array(_) | Json::Object(_)) => {
                has_paths = true;
                body.script_paths(&mut common, field)?;
            }
            ("gap_policy", Json::String(_)) => common.insert_zeros = gap_policy(field)?,
            _ => return Err(body.unknown_key(field)),
        }
    }
    if !has_paths {
        return Err(body.missing("buckets_path", "bucket_selector "));
    }
    let script = script.ok_or_else(|| body.missing("script", "bucket_selector "))?;
    let script = script::parse(body.kind, script)?;
    Ok(common.pipeline(Kind::BucketSelector(script)))
}

mod sort;

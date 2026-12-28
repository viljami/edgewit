//! Searches on a rollup index (ADR 0013, 0393). The request is in the terms of the source, and is rewritten to read the
//! documents of a job: `<field>.date_histogram`, `<field>.min`, …. The buckets count the documents behind them
//! ([`crate::aggs::weights`]), and averages go by the number of values, as in OpenSearch's rollup search.

mod aggs;
mod fields;
mod query;
mod words;

use serde_json::{Value, json};

use self::fields::Fields;
use super::{Dimension, Job, run::owners};
use crate::{
    aggs::calendar,
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    json_tree::{self, Node},
    search::request::{self, SearchRequest},
};

/// Rewrites `parsed`, the search of `body` on `indices`, if one of them is a rollup index. The body to send to other
/// nodes instead, when it changes. It reads one of the jobs that can answer, or with `searches_all` each of them.
///
/// # Errors
///
/// What a rollup search refuses, as OpenSearch fails it on a shard: a size other than 0, indices without a job, a query
/// or an aggregation that no job can answer.
pub fn rewrite(
    indices: &[&IndexMeta],
    jobs: &[Job],
    parsed: &mut SearchRequest,
    body: &[u8],
    searches_all: bool,
) -> Result<Option<Vec<u8>>, IndexError> {
    let Some(first) = indices.iter().find(|meta| meta.settings.rollup_index) else {
        return Ok(None);
    };
    let node = request::body(body)?;
    let rewritten =
        rewritten(indices, jobs, (node.as_ref(), parsed.size), searches_all).map_err(|err| {
            if err.kind == ErrorKind::IllegalArgumentException {
                err.on_shard(&first.name)
            } else {
                err
            }
        })?;
    let Some(rewritten) = rewritten else {
        return Ok(None);
    };
    let text = rewritten.to_string().into_bytes();
    let node = request::body(&text)?;
    let read = request::search(node.as_ref(), None, None)?;
    (parsed.query, parsed.aggs) = (read.query, read.aggs);
    Ok(Some(text))
}

fn refused(why: impl Into<String>) -> IndexError {
    IndexError::illegal_argument(why)
}

/// The body for the documents of the job that answers `body`, `None` when it asks for no field.
fn rewritten(
    indices: &[&IndexMeta],
    jobs: &[Job],
    (body, size): (Option<&Node>, u64),
    searches_all: bool,
) -> Result<Option<Value>, IndexError> {
    let field = |name: &str| {
        let mut fields = body.and_then(Node::fields).unwrap_or_default().iter();
        fields.find(|field| field.name == name)
    };
    if size != 0 {
        // OpenSearch's default is "none given" until a search runs.
        let given = field("size").map_or("-1".to_owned(), |_| size.to_string());
        return Err(refused(format!(
            "Rollup search must have size explicitly set to 0, but found {given}"
        )));
    }
    let kept: Vec<Vec<Job>> = indices.iter().map(|index| jobs_of(index, jobs)).collect();
    for (index, kept) in indices.iter().zip(&kept) {
        if !index.settings.rollup_index {
            return Err(refused("Not all indices have rollup job"));
        }
        if kept.is_empty() {
            return Err(refused("No rollup job associated with target_index"));
        }
    }
    let read = |fields: &mut Fields<'_>| -> Result<Value, IndexError> {
        let mut read = json!({});
        if let Some(query) = field("query") {
            read["query"] = query::rewrite(&query.value, fields)?;
        }
        if let Some(aggs) = field("aggs").or_else(|| field("aggregations")) {
            read["aggs"] = aggs::rewrite(&aggs.value, fields)?;
        }
        Ok(read)
    };
    let mut asked = Fields::default();
    read(&mut asked)?;
    if asked.is_empty() {
        return Ok(None);
    }
    let job = pick(&kept, &asked)?;
    // OpenSearch compares the ids of one job or of several with `terms`.
    let ids: Vec<&String> = if searches_all {
        let able = kept.iter().flatten().filter(|job| asked.are_in(job));
        able.map(|job| &job.id).collect()
    } else {
        vec![&job.id]
    };
    let mut rewritten = body.map_or_else(|| json!({}), Node::to_value);
    if let Some(body) = rewritten.as_object_mut() {
        body.remove("aggregations");
    }
    let mut read = read(&mut Fields::of(job))?;
    if let Some(query) = read.get_mut("query") {
        // Without a query OpenSearch reads the documents of every job.
        *query = json!({"bool": {
            "must": [query.take()],
            "filter": [{"terms": {"rollup._id": ids}}],
        }});
    }
    if let (Value::Object(body), Value::Object(read)) = (&mut rewritten, read) {
        body.extend(read);
    }
    Ok(Some(rewritten))
}

/// The jobs whose documents `index` has. A target from before release 25 does not say which, so it has those of `jobs`
/// that write to it.
fn jobs_of(index: &IndexMeta, jobs: &[Job]) -> Vec<Job> {
    let read = |(id, job): (&String, &Value)| {
        let node = json_tree::parse(&job.to_string()).ok()?;
        Job::read(id, &node, 0).ok()
    };
    let own: Vec<Job> = owners(index).filter_map(read).collect();
    if !own.is_empty() {
        return own;
    }
    let to_it = |job: &&Job| job.target_index == index.name;
    jobs.iter().filter(to_it).cloned().collect()
}

/// The job that has every field `asked` for: of several the one with the widest interval, which has the fewest documents, and
/// the last by its id when they are as wide.
fn pick<'a>(kept: &'a [Vec<Job>], asked: &Fields<'_>) -> Result<&'a Job, IndexError> {
    let mut able: Vec<&Job> = kept
        .iter()
        .flatten()
        .filter(|job| asked.are_in(job))
        .collect();
    able.sort_by(|a, b| a.id.cmp(&b.id));
    let widest = able.into_iter().reduce(
        |kept, job| {
            if width(kept) > width(job) { kept } else { job }
        },
    );
    widest.ok_or_else(|| {
        let missing = kept
            .last()
            .map_or_else(String::new, |jobs| asked.missing(jobs));
        refused(format!(
            "Could not find a rollup job that can answer this query because [{missing}]"
        ))
    })
}

/// About how many milliseconds a bucket of `job` covers.
fn width(job: &Job) -> i64 {
    let mut dimensions = job.dimensions.iter();
    let width = dimensions.find_map(|dimension| match dimension {
        Dimension::DateHistogram {
            interval_kind,
            interval,
            ..
        } => {
            let interval = calendar::parse(interval_kind, interval).ok()?;
            Some(calendar::next(interval, 0))
        }
        _ => None,
    });
    width.unwrap_or(0)
}

#[cfg(test)]
mod tests;

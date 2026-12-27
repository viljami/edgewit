//! The fields that a search on a rollup index asks for, and those that a job keeps for them.

use crate::rollup::{Dimension, Job, MetricField};

/// What a search wants of a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// Its groups of one kind, such as `terms`.
    Groups(&'static str),
    /// Its groups, whichever kind they are.
    AnyGroups,
    /// A metric.
    Metric(&'static str),
}

/// First, the fields that a search asks for are collected; then, with a job, each one is told where that job has it.
#[derive(Debug, Default)]
pub struct Fields<'a> {
    asked: Vec<(String, Use)>,
    job: Option<&'a Job>,
}

impl<'a> Fields<'a> {
    pub fn of(job: &'a Job) -> Self {
        Self {
            asked: Vec::new(),
            job: Some(job),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.asked.is_empty()
    }

    /// Where the documents of the job have `field` for `wanted`.
    pub fn path(&mut self, field: &str, wanted: Use) -> String {
        if let Some(job) = self.job {
            return place(job, field, wanted).unwrap_or_default();
        }
        let asked = (field.to_owned(), wanted);
        if !self.asked.contains(&asked) {
            self.asked.push(asked);
        }
        String::new()
    }

    /// The time zone in which the job rounds the dates of `field`, if that is not UTC.
    pub fn zone(&self, field: &str) -> Option<String> {
        let mut groups = self.job?.dimensions.iter().rev();
        groups.find_map(|group| match group {
            Dimension::DateHistogram {
                source_field,
                timezone,
                ..
            } if source_field == field => timezone.clone(),
            _ => None,
        })
    }

    /// Whether `job` has all that was asked for.
    pub fn are_in(&self, job: &Job) -> bool {
        let mut asked = self.asked.iter();
        asked.all(|(field, wanted)| place(job, field, *wanted).is_some())
    }

    /// What was asked for that none of `jobs` has, in OpenSearch's words.
    pub fn missing(&self, jobs: &[Job]) -> String {
        let is_known = |field: &str| {
            let mut jobs = jobs.iter();
            jobs.any(|job| {
                let mut groups = job.dimensions.iter();
                let mut metrics = job.metrics.iter();
                groups.any(|group| group.source_field() == field)
                    || metrics.any(|metric| metric.source_field == field)
            })
        };
        let is_kept = |field: &str, wanted| {
            let mut jobs = jobs.iter();
            jobs.any(|job| place(job, field, wanted).is_some())
        };
        let missing = self
            .asked
            .iter()
            .filter(|(field, wanted)| !is_kept(field, *wanted));
        let missing = missing.map(|(field, wanted)| match wanted {
            _ if !is_known(field) => format!("missing field {field}"),
            Use::Groups(kind) => format!("missing {kind} grouping on {field}"),
            Use::AnyGroups => format!("missing grouping on {field}"),
            Use::Metric(name) => format!("missing {name} aggregation on {field}"),
        });
        missing.collect::<Vec<_>>().join(", ")
    }
}

/// Where the documents of `job` have `field` for `wanted`, if it keeps that.
fn place(job: &Job, field: &str, wanted: Use) -> Option<String> {
    let groups = |kind: Option<&str>| {
        let mut groups = job.dimensions.iter().rev();
        let group = groups.find(|group| {
            group.source_field() == field && kind.is_none_or(|kind| kind == group.kind())
        });
        group.map(Dimension::path)
    };
    match wanted {
        Use::Groups(kind) => groups(Some(kind)),
        Use::AnyGroups => groups(None),
        Use::Metric(name) => {
            let mut kept = job.metrics.iter().filter(|kept| kept.source_field == field);
            let has = |kept: &MetricField| kept.metrics.iter().any(|metric| metric.name() == name);
            let kept_as = if name == "cardinality" { "hll" } else { name };
            kept.any(has).then(|| format!("{field}.{kept_as}"))
        }
    }
}

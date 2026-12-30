//! An aggregation tree resolved against one shard's mappings: which values each aggregation reads, how they show,
//! and OpenSearch's shard-time errors (a field type an aggregation cannot use, a bad order path, a missing
//! interval or range list).

use std::sync::Arc;

use serde_json::Value;
use tantivy::{DocId, SegmentReader};

use bounds::{accepted, asked_ranges, bound, check_interval, is_missing, missing, no_ranges};
use place::Place;

use super::{
    computed::{self, Computed},
    decimal::Decimal,
    histogram::limits::{self, Span},
    include::Accept,
    ip_range::IpRanges,
    joined::Way,
    request::{Agg, AggKind},
    scripted::{Metric, Reduce},
    significant::text,
    values::{Key, Typed, Val},
};
use crate::{
    analysis::Analyzer,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
    moment::Unit,
    restrict::Masked,
    scripts::Shelf,
    search::column::Columns,
    store::NORMS,
};

/// One aggregation resolved for a shard.
#[derive(Debug, Clone)]
pub struct Plan {
    /// The `_fields` path read.
    pub path: String,
    /// Whether the mappings have the field. Its column may be there when they do not: they lack the fields that
    /// field-level security hides.
    is_mapped: bool,
    /// Whether what it runs on has the field: documents do not have those of their `nested` objects.
    is_held: bool,
    pub typed: Typed,
    /// What the column counts, for a date: an aggregation reads milliseconds.
    pub dates: Option<Unit>,
    /// The `format` of numbers.
    pub decimal: Option<Decimal>,
    /// What the aggregation makes of a point.
    pub place: Option<Place>,
    /// The `missing` value, as the field reads it.
    pub missing: Option<Val>,
    /// `range` bounds as numbers: `(from, to)`.
    pub ranges: Vec<bounds::Ends>,
    /// The `extended_bounds` and the `hard_bounds` of a histogram.
    pub extended: Span,
    pub hard: Span,
    /// The type of the ends of the ranges that a histogram is of.
    pub ends: Option<FieldType>,
    /// The path of the objects a `nested` or `reverse_nested` leads to, empty for the documents; none when the shard has
    /// no such field.
    pub target: Option<String>,
    /// The way that a `children` or `parent` takes; none when the shard has no such relation.
    pub way: Option<Arc<Way>>,
    /// Which values get a bucket, when only some do (`include`, `exclude`).
    pub accept: Option<Arc<Accept>>,
    /// What splits text into words, for a `significant_text`.
    pub analyzer: Option<Analyzer>,
    /// What a script makes of the values, or gives instead of them.
    pub computed: Option<Computed>,
    /// The scripts of a `scripted_metric` that a shard runs, and the one that joins what they give.
    pub metric: Option<Arc<Metric>>,
    pub reduce: Option<Arc<Reduce>>,
    /// The stored scripts, which one of the aggregation may be.
    pub scripts: Shelf,
    /// What masks the user's view of the values.
    masks: Option<Masked>,
    pub subs: Vec<Plan>,
}

impl Plan {
    /// Takes the place of this plan of `agg`, of a shard without the field, when `other`, of another shard, has it: the
    /// first that finds values shows them. OpenSearch shows other aggregations as the first shard has them.
    pub fn settle(&mut self, agg: &Agg, mut other: Self) {
        let mut subs = std::mem::take(&mut self.subs);
        let others = std::mem::take(&mut other.subs);
        for ((kept, sub), plan) in subs.iter_mut().zip(&agg.subs).zip(others) {
            kept.settle(sub, plan);
        }
        let is_found = matches!(
            agg.kind,
            AggKind::Terms { .. } | AggKind::RareTerms(_) | AggKind::Significant(_)
        );
        if is_found && !self.is_mapped && other.is_mapped {
            *self = other;
        }
        self.subs = subs;
    }

    /// The columns of the values in `segment`: none of a field without a mapping.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn columns(&self, segment: &SegmentReader) -> tantivy::Result<Columns> {
        if self.computed.is_some() {
            // They are what the script reads ([`super::computed::On`]), not what is aggregated.
            return Ok(Columns::default());
        }
        self.stored(segment)
    }

    /// The same, whether a script reads them or the aggregation itself.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn stored(&self, segment: &SegmentReader) -> tantivy::Result<Columns> {
        if self.is_mapped && self.is_held && self.typed == Typed::Pieces {
            Columns::open_in(segment, NORMS, &self.path)
        } else if self.is_mapped && self.is_held {
            let columns = Columns::in_millis(segment, &self.path, self.dates)?;
            Ok(columns.masked(self.masks.as_ref(), &self.path))
        } else {
            Ok(Columns::default())
        }
    }

    /// A number as text: in the aggregation's `format`, or as the field shows it ([`Typed::text`]).
    #[must_use]
    pub fn text(&self, value: f64) -> Option<String> {
        match &self.decimal {
            Some(decimal) => Some(decimal.show(value)),
            None => self.typed.text(value),
        }
    }

    /// The text of a bucket's key that is a value of the field, with every digit of a whole number. A pattern changes
    /// nothing about an `unsigned_long`, which has a text only beside one, or if the aggregation `always` tells it, as in
    /// OpenSearch.
    #[must_use]
    pub fn text_of_key(&self, key: &Key, always: bool) -> Option<String> {
        if self.typed == Typed::Unsigned {
            let digits = match key {
                Key::Long(n) => n.to_string(),
                Key::Big(n) => n.to_string(),
                // What a script made of one.
                _ => return key.number().and_then(|n| self.text(n.as_f64())),
            };
            return (always || self.decimal.is_some()).then_some(digits);
        }
        match (key, &self.decimal) {
            (Key::Long(n), Some(decimal)) => Some(decimal.show_whole(*n)),
            (Key::Long(_) | Key::Double(_), _) => key.number().and_then(|n| self.text(n.as_f64())),
            _ => None,
        }
    }

    /// Fills `values` with the values of `doc`, or the `missing` value when it has none.
    pub fn values(&self, columns: &Columns, doc: DocId, values: &mut Vec<Val>) {
        let typed = match self.ends {
            Some(_) => &Typed::Range,
            None => &self.typed,
        };
        typed.values_into(columns, doc, values);
        self.finish(values);
    }

    /// Makes of `values`, those of a document, what the aggregation takes.
    pub fn finish(&self, values: &mut Vec<Val>) {
        if values.is_empty()
            && let Some(missing) = &self.missing
        {
            values.push(missing.clone());
        }
        if let Some(place) = &self.place {
            if self.typed == Typed::Pieces {
                place.reach(values);
            } else {
                place.read(values);
            }
        }
        if let Some(accept) = &self.accept {
            values.retain(|value| accept.takes(&value.key()));
        }
    }
}

/// Resolves `aggs` for a shard with `mappings`, for a user who sees fields as `masks` shows them.
///
/// # Errors
///
/// OpenSearch's shard errors, to be wrapped as a search phase failure.
pub fn resolve(
    aggs: &[Agg],
    mappings: &Mappings,
    masks: Option<&Masked>,
) -> Result<Vec<Plan>, IndexError> {
    let mut plans = resolve_in(aggs, mappings, "")?;
    if masks.is_some() {
        cover(&mut plans, masks);
    }
    super::varied::check_place(aggs, false)?;
    Ok(plans)
}

/// Lets `plans` read the values as `masks` shows them.
fn cover(plans: &mut [Plan], masks: Option<&Masked>) {
    for plan in plans {
        plan.masks = masks.cloned();
        cover(&mut plan.subs, masks);
    }
}

/// Resolves `aggs` on the objects at `scope`, empty for documents.
fn resolve_in(aggs: &[Agg], mappings: &Mappings, scope: &str) -> Result<Vec<Plan>, IndexError> {
    let resolved = aggs.iter().map(|agg| {
        if let AggKind::Composite(composite) = &agg.kind {
            composite.check()?;
        }
        super::matrix::check(agg, mappings)?;
        plan(agg, mappings, scope)
    });
    let plans: Vec<Plan> = resolved.collect::<Result<_, _>>()?;
    for agg in aggs {
        if let AggKind::Composite(composite) = &agg.kind {
            let chain = super::composite::chain_of(&agg.name);
            let place = aggs.iter().position(|agg| agg.name == chain);
            if let Some(plan) = place.and_then(|place| plans.get(place)) {
                super::composite::page::check_after(composite, plan)?;
            }
        }
    }
    Ok(plans)
}

/// The name of the type of `field` at `path` in errors.
fn kind<'a>(mappings: &'a Mappings, path: &str, field: Option<&'a FieldType>) -> &'a str {
    field.map_or("keyword", |field| {
        fields::mapped_name(mappings, path, field)
    })
}

fn plan(agg: &Agg, mappings: &Mappings, scope: &str) -> Result<Plan, IndexError> {
    let path = agg.source.field.clone().unwrap_or_default();
    let (field, typed, analyzer) = if let Some(words) = text::plan(agg, mappings, &path)? {
        (None, words.0, words.1)
    } else {
        let (field, typed) = field_of(agg, mappings, &path)?;
        (field, typed, None)
    };
    check_searchable(agg, mappings, &path)?;
    let decimal = if agg.source.field.is_none() && typed == Typed::Keyword {
        // OpenSearch does not look at the format of the texts of a script.
        None
    } else {
        kinds::decimal(agg, &path, kind(mappings, &path, field), &typed)?
    };
    let computed = Computed::of(agg, field, &typed);
    let typed = computed::made(agg, typed)?;
    let date_format = field
        .filter(|field| matches!(field, FieldType::Date(_) | FieldType::DateNanos(_)))
        .map(|field| fields::date_format(field).to_owned());
    let number = |value: &Value| match (&decimal, value) {
        (Some(decimal), Value::String(text)) => decimal.read(text),
        _ => bound(value, date_format.as_deref()),
    };
    check_interval(agg)?;
    let mut ranges = Vec::new();
    match &agg.kind {
        AggKind::Range {
            ranges: specs,
            dates,
            ..
        } => {
            let own = (date_format.as_deref(), &typed);
            ranges = asked_ranges(agg, (specs, dates.as_ref()), own, number)?;
        }
        AggKind::IpRange(IpRanges { ranges, .. }) if ranges.is_empty() => {
            return Err(no_ranges(agg));
        }
        AggKind::GeoDistance(rings) if rings.rings.is_empty() => return Err(no_ranges(agg)),
        // OpenSearch has nothing to sample then, and looks no further.
        AggKind::Sampler(asked) if asked.each.is_some() && is_missing(agg, &typed) => {}
        AggKind::Sampler(asked) => asked.check(&agg.subs)?,
        AggKind::AutoDates(asked) => asked.check()?,
        AggKind::Varied(asked) => asked.check(&agg.name)?,
        AggKind::GeoDistance(rings) => {
            let ends = rings.rings.iter().map(|ring| (ring.from, ring.to));
            ranges.extend(ends.map(|(from, to)| (Some(from), Some(to))));
        }
        AggKind::Terms { order, .. } => order::check(&agg.subs, order)?,
        AggKind::Histogram { frame, .. } | AggKind::DateHistogram { frame, .. } => {
            order::check(&agg.subs, &frame.order)?;
        }
        _ => {}
    }
    let accept = accepted(agg, &typed)?;
    let [extended, hard] = limits::resolve(agg, &typed, decimal.as_ref())?;
    let ends = ends(agg, field, kind(mappings, &path, field))?;
    // OpenSearch reads one for sketches, and counts nothing for it.
    let missing = missing(agg, &typed)?.filter(|_| typed != Typed::Sketch);
    let typed = typed.widened(missing.as_ref());
    kinds::check_whole(agg, &typed)?;
    let (target, inside) = super::nested::target(agg, mappings, scope)?;
    Ok(Plan {
        is_held: !scope.is_empty() || mappings.holds(scope, &path),
        decimal,
        place: Place::of(agg),
        missing,
        path,
        is_mapped: field.is_some(),
        dates: field.and_then(Unit::of),
        typed,
        ranges,
        extended,
        hard,
        ends,
        target,
        way: way(agg, mappings),
        accept: accept.map(Arc::new),
        analyzer,
        computed,
        metric: None,
        reduce: None,
        scripts: Shelf::default(),
        masks: None,
        subs: resolve_in(&agg.subs, mappings, inside)?,
    })
}

/// How `children` and `parent` get to the other side.
fn way(agg: &Agg, mappings: &Mappings) -> Option<Arc<super::joined::Way>> {
    let AggKind::Joined(joined) = &agg.kind else {
        return None;
    };
    joined.way(mappings).map(Arc::new)
}

/// The type of the ranges that `agg` makes buckets of, for a histogram of a `field` of ranges.
fn ends(agg: &Agg, field: Option<&FieldType>, name: &str) -> Result<Option<FieldType>, IndexError> {
    let Some(FieldType::Range(ends)) = field else {
        return Ok(None);
    };
    kinds::check_ends(agg, ends, name)?;
    Ok(is_histogram(agg).then(|| (**ends).clone()))
}

/// The field at `path` that `agg` reads, and what as.
fn field_of<'a>(
    agg: &Agg,
    mappings: &'a Mappings,
    path: &str,
) -> Result<(Option<&'a FieldType>, Typed), IndexError> {
    let weight = match &agg.kind {
        AggKind::WeightedAvg(weight) => weight.field.as_deref().unwrap_or_default(),
        _ => "",
    };
    let weight = (weight, fields::with_doc_values(mappings, weight)?);
    let check_weight = || {
        let (path, field) = weight;
        kinds::check_weight(&Typed::of(field, None), path, kind(mappings, path, field))
    };
    let is_made = agg.source.script.is_some() || agg.source.derived.is_some();
    if agg.source.field.is_none() && is_made {
        return Ok((None, computed::alone(agg)?));
    }
    // OpenSearch refuses a weight that is no number before it looks at the value, but a point after.
    if !matches!(weight.1, Some(FieldType::GeoPoint)) {
        check_weight()?;
    }
    let field = fields::with_doc_values(mappings, path)?;
    let typed = Typed::of(field, agg.source.format.as_deref());
    let typed = match agg.source.value_type {
        Some(given) => {
            let kind = field.map(|_| kind(mappings, path, field));
            given.on(agg, (path, kind), typed)?
        }
        None => typed,
    };
    let typed = match (
        kinds::check(agg, path, kind(mappings, path, field), typed)
            .map_err(|refused| computed::refusal(agg, refused))?,
        field,
    ) {
        // A histogram of dates shows its keys as such.
        (_, Some(FieldType::Range(ends)))
            if is_histogram(agg) && matches!(**ends, FieldType::Date(_)) =>
        {
            Typed::of(Some(ends), agg.source.format.as_deref())
        }
        (typed, _) => typed,
    };
    check_weight()?;
    Ok((field, typed))
}

fn is_histogram(agg: &Agg) -> bool {
    matches!(
        agg.kind,
        AggKind::Histogram { .. } | AggKind::DateHistogram { .. }
    )
}

/// Refuses significant values of a field at `path` that no query finds.
fn check_searchable(agg: &Agg, mappings: &Mappings, path: &str) -> Result<(), IndexError> {
    if matches!(agg.kind, AggKind::Significant(_)) && !mappings.is_indexed(path) {
        return Err(IndexError::illegal_argument(format!(
            "SignificantText aggregation requires fields to be searchable, but [{path}] is not"
        )));
    }
    Ok(())
}

mod bounds;
pub(super) mod kinds;
mod order;
mod place;

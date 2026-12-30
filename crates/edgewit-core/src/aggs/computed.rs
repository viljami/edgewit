//! A `script` as the source of an aggregation's values (ADR 0489): it gives them from the whole document, or makes others of
//! those of a field, one at a time as `_value`.
//! <https://docs.opensearch.org/3.10/aggregations/>

use std::sync::Arc;

use edgewit_painless::value::{Object, Value, items, show};
use tantivy::DocId;

use super::{
    plan::{Plan, kinds},
    reader::Reader,
    request::{Agg, AggKind, Metric, Scoring},
    sample::Scored,
    value_type::ValueType,
    values::{Typed, Val},
};
use crate::{
    error::{ErrorKind, IndexError},
    mapping::{DEFAULT_DATE_FORMAT, FieldType},
    painless::{For, wrong_class},
    search::{
        column::Columns,
        compile::Context,
        derived::{self, OnDocuments, OnShard},
        scripted::{OnSegment, Scripted},
    },
    stop,
};

/// Whether an aggregation of type `name` takes a `script`.
#[must_use]
pub fn is_read(name: &str) -> bool {
    !matches!(
        name,
        "ip_range"
            | "geo_bounds"
            | "geohash_grid"
            | "geotile_grid"
            | "geohex_grid"
            | "significant_text"
    )
}

/// What becomes of what a script gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    Texts,
    /// Numbers without their fractions.
    Whole,
    Doubles,
}

/// A script that gives the values of an aggregation.
#[derive(Debug, Clone)]
pub struct Computed {
    reads: Reads,
    /// Whether it makes values of those of a field.
    is_each: bool,
    /// Whether each value counts, also one that a document has several times.
    is_counted: bool,
    /// Whether its values are shown.
    is_shown: bool,
    scoring: Scoring,
    /// The script on the shard; none where only the answer is put together.
    script: Option<Scripted>,
    /// The derived field whose script it is.
    derived: Option<OnShard>,
}

impl Computed {
    /// What the script of `agg` does, on a `field` whose values are read as `typed`. OpenSearch forgets the one beside a
    /// field of points, shapes or ranges.
    #[must_use]
    pub fn of(agg: &Agg, field: Option<&FieldType>, typed: &Typed) -> Option<Self> {
        if agg.source.script.is_none() && agg.source.derived.is_none() {
            return None;
        }
        let is_each = agg.source.field.is_some();
        let is_whole = agg.source.derived.is_none();
        let is_whole = match agg.kind {
            AggKind::DateHistogram { .. } | AggKind::AutoDates(_) => true,
            AggKind::Terms { .. }
            | AggKind::RareTerms(_)
            | AggKind::Cardinality { .. }
            | AggKind::Sampler(_) => is_whole && !is_each && *typed != Typed::Double,
            _ => false,
        };
        let reads = match typed {
            Typed::GeoPoint | Typed::Shape | Typed::Pieces | Typed::Range | Typed::Sketch => {
                return None;
            }
            _ if matches!(field, Some(FieldType::Range(_))) => return None,
            Typed::Unmapped | Typed::Keyword | Typed::Written | Typed::Ip => Reads::Texts,
            _ if is_whole => Reads::Whole,
            _ => Reads::Doubles,
        };
        Some(Self {
            reads,
            is_each,
            is_counted: matches!(agg.kind, AggKind::Metric(_)),
            is_shown: matches!(agg.kind, AggKind::Terms { .. } | AggKind::RareTerms(_)),
            scoring: agg.source.scoring,
            script: None,
            derived: None,
        })
    }

    /// Replaces the values of `reader` with what the script makes of `doc`. An error ends the search.
    pub fn read(&self, reader: &mut Reader, plan: &Plan, doc: DocId) {
        let mut values = std::mem::take(&mut reader.values);
        values.clear();
        if !stop::late()
            && let Err(error) = self.values(reader, plan, doc, &mut values)
        {
            values.clear();
            stop::fail(error);
        }
        reader.values = values;
    }

    fn values(
        &self,
        reader: &Reader,
        plan: &Plan,
        doc: DocId,
        values: &mut Vec<Val>,
    ) -> Result<(), IndexError> {
        let Some(on) = &reader.computed else {
            return Err(on_read_objects());
        };
        let score = match self.scoring {
            Scoring::Real => reader.score(&on.script, doc),
            _ => 0.0,
        };
        if let Some(derived) = &on.derived {
            for value in derived.values(doc, false)? {
                values.push(self.derived(plan, &value)?);
            }
        } else if self.is_each {
            plan.typed.values_into(&on.columns, doc, values);
            values.sort_by_key(Val::key);
            for value in &mut *values {
                let given = self.given(plan, value);
                *value = self.made(plan, &on.script.value(doc, score, given)?)?;
            }
        } else {
            let made = on.script.value(doc, score, Value::Null)?;
            match (&made, items(&made)) {
                (Value::Null, _) => {}
                (_, Some(items)) => {
                    for item in &items {
                        values.push(self.read_one(plan, item)?);
                    }
                }
                _ => values.push(self.read_one(plan, &made)?),
            }
        }
        let is_text = plan.typed == Typed::Ip && on.derived.is_none();
        if is_text && self.is_shown && !values.is_empty() {
            // OpenSearch takes the text for the 16 bytes of an address.
            return Err(IndexError::illegal_argument(
                "encoded bytes are of incorrect length",
            ));
        }
        values.sort_by_key(Val::key);
        if self.reads == Reads::Texts && !self.is_counted {
            values.dedup();
        }
        Ok(())
    }

    /// `value`, one of the field, as `_value`.
    fn given(&self, plan: &Plan, value: &Val) -> Value {
        match (self.reads, value) {
            (Reads::Texts, Val::Text(text)) if plan.typed == Typed::Ip => {
                crate::ip::decode(text).map_or(Value::Null, Value::text)
            }
            (Reads::Texts, Val::Text(text)) => Value::Text(Arc::clone(text)),
            (Reads::Whole, value) => value.millis().map_or(Value::Null, Value::Long),
            (_, value) => value.number().map_or(Value::Null, Value::Double),
        }
    }

    /// What the script `gave` for one value of the field.
    fn made(&self, plan: &Plan, gave: &Value) -> Result<Val, IndexError> {
        let missing = |call: &str, what: &str| {
            let why = format!("Cannot invoke \"{call}\" because {what} is null");
            Err(IndexError::of(ErrorKind::NullPointerException, why))
        };
        match (self.reads, gave) {
            (Reads::Texts, Value::Null) => missing("Object.toString()", "\"run\""),
            (Reads::Texts, _) => Ok(text(gave)),
            (_, Value::Null) => {
                let of = if self.reads == Reads::Whole {
                    "long"
                } else {
                    "double"
                };
                let what =
                    "the return value of \"org.opensearch.script.AggregationScript.execute()\"";
                missing(&format!("java.lang.Number.{of}Value()"), what)
            }
            _ => self
                .number(plan, gave)
                .ok_or_else(|| wrong_class(gave, "java.lang.Number")),
        }
    }

    /// `value`, or one of a list that the script gave.
    fn read_one(&self, plan: &Plan, value: &Value) -> Result<Val, IndexError> {
        if self.reads == Reads::Texts {
            return Ok(text(value));
        }
        let number = match value {
            Value::Bool(flag) => Some(Value::Int(i32::from(*flag))),
            Value::Object(object) => match &**object {
                Object::Time(time @ edgewit_painless::time::Time::Zoned(..)) => {
                    time.millis().map(Value::Long)
                }
                _ => None,
            },
            _ => None,
        };
        let number = number.as_ref().unwrap_or(value);
        self.number(plan, number).ok_or_else(|| {
            let shown = show(value);
            IndexError::of(
                ErrorKind::AggregationExecutionException,
                format!("Unsupported script value [{shown}], expected a number, date, or boolean"),
            )
        })
    }

    /// `value`, one of a derived field.
    fn derived(&self, plan: &Plan, value: &Value) -> Result<Val, IndexError> {
        if plan.typed != Typed::Ip {
            return self.read_one(plan, value);
        }
        let shown = show(value);
        let address = crate::ip::encode(&shown).ok_or_else(|| {
            let why = format!("'{shown}' is not an IP string literal.");
            IndexError::illegal_argument(why)
        })?;
        Ok(Val::Text(address.into()))
    }

    /// `value` as the number that is counted; none for what is no number in Java.
    fn number(&self, plan: &Plan, value: &Value) -> Option<Val> {
        if matches!(value, Value::Char(_)) {
            return None;
        }
        match self.reads {
            Reads::Whole => value.as_long().map(|whole| match plan.typed {
                Typed::Unsigned => Val::of(whole.cast_unsigned()),
                _ => Val::Int(whole),
            }),
            _ => value.as_double().map(Val::Float),
        }
    }
}

/// `value` as Java writes it.
fn text(value: &Value) -> Val {
    let shown = match value {
        Value::Null => String::new(),
        value => show(value),
    };
    Val::Text(shown.into())
}

/// The error where objects are read of `_source`, on which no script can run.
pub(super) fn on_read_objects() -> IndexError {
    IndexError::illegal_argument(
        "a script inside a [nested] aggregation is not supported by Edgewit where the objects have to be read from [_source]: for a user whose roles hide or mask fields, and on fields whose columns do not tell the objects apart",
    )
}

/// What `agg` takes the values of its script for, which has no field.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for values that the aggregation cannot use, and `aggregation_execution_exception`
/// for one of points.
pub fn alone(agg: &Agg) -> Result<Typed, IndexError> {
    if let Some(taken) = &agg.source.derived {
        derived::taken::check(agg, taken)?;
    }
    let typed = match (&agg.kind, agg.source.value_type) {
        (AggKind::GeoDistance(_) | AggKind::GeoCentroid, _) => {
            return Err(IndexError::of(
                ErrorKind::AggregationExecutionException,
                "value source of type [geopoint] is not supported by scripts",
            ));
        }
        (AggKind::Significant(_), _) => {
            // OpenSearch fails on it, without a reason.
            return Err(IndexError::illegal_argument(format!(
                "[{}] needs a [field] beside its [script]",
                agg.kind.name()
            )));
        }
        // Only the keys of a `terms` are shown without a sign.
        (AggKind::RareTerms(_), Some(ValueType::Unsigned)) => Typed::Integer,
        (AggKind::Metric(_), Some(ValueType::Unsigned)) => Typed::Double,
        (_, Some(given)) => of_type(given, agg),
        (
            AggKind::DateHistogram { .. }
            | AggKind::AutoDates(_)
            | AggKind::Range { dates: Some(_), .. },
            None,
        ) => of_type(ValueType::Date, agg),
        (
            AggKind::Terms { .. }
            | AggKind::RareTerms(_)
            | AggKind::Cardinality { .. }
            | AggKind::Metric(Metric::ValueCount)
            | AggKind::Missing
            | AggKind::Sampler(_),
            None,
        ) => Typed::Keyword,
        _ => Typed::Double,
    };
    kinds::check(agg, "", "", typed).map_err(|refused| refusal(agg, refused))
}

fn of_type(given: ValueType, agg: &Agg) -> Typed {
    match given {
        ValueType::Number => Typed::Integer,
        ValueType::Double => Typed::Double,
        ValueType::Unsigned => Typed::Unsigned,
        ValueType::Bool => Typed::Bool,
        ValueType::Text => Typed::Keyword,
        ValueType::Ip => Typed::Ip,
        ValueType::Date => {
            let format = agg.source.format.as_deref();
            Typed::Date(format.unwrap_or(DEFAULT_DATE_FORMAT).to_owned())
        }
    }
}

/// The error of `agg` for values that it cannot use, which without a script is `refused`.
#[must_use]
pub fn refusal(agg: &Agg, refused: IndexError) -> IndexError {
    let is_made = agg.source.script.is_some() || agg.source.derived.is_some();
    if !is_made || matches!(agg.kind, AggKind::WeightedAvg(_)) {
        return refused;
    }
    let given = agg.source.value_type;
    let given = given.filter(|_| agg.source.derived.is_none());
    let given = given.map_or("unknown type", ValueType::name);
    let name = match (&agg.kind, agg.source.scoring) {
        (AggKind::Terms { .. }, Scoring::Zero) => "multi_terms",
        (kind, _) => kind.name(),
    };
    IndexError::illegal_argument(format!(
        "Script yielding [{given}] is not supported for aggregation [{name}]"
    ))
}

/// What `agg` reads what its script makes of values that are `typed` as: a script may make a fraction of a whole number.
///
/// # Errors
///
/// Those of [`kinds::check_whole`].
pub fn made(agg: &Agg, typed: Typed) -> Result<Typed, IndexError> {
    if agg.source.script.is_none() || agg.source.field.is_none() {
        return Ok(typed);
    }
    match typed {
        Typed::Integer | Typed::Float => Ok(Typed::Double),
        Typed::Bool | Typed::Date(_) | Typed::Unsigned => {
            kinds::check_whole(agg, &Typed::Double).map(|()| typed)
        }
        typed => Ok(typed),
    }
}

/// The script of an aggregation on a segment.
pub struct On {
    script: OnSegment,
    derived: Option<OnDocuments>,
    /// The field whose values it gets.
    columns: Columns,
}

/// Gives `readers`, those of `plans`, their scripts, which `on` opens where they are, and the `columns` of their fields.
///
/// # Errors
///
/// Those of `columns`.
pub fn open(
    plans: &[Plan],
    readers: &mut [Reader],
    on: &dyn Fn(&Scripted) -> OnSegment,
    columns: &dyn Fn(&Plan) -> tantivy::Result<Columns>,
) -> tantivy::Result<()> {
    for (plan, reader) in plans.iter().zip(readers) {
        if let Some(computed) = &plan.computed
            && let Some(script) = &computed.script
        {
            let derived = computed.derived.as_ref();
            reader.computed = Some(On {
                derived: derived.map(|field| field.by(on(script))),
                script: on(script),
                columns: columns(plan)?,
            });
        }
        if let Some(metric) = &plan.metric {
            reader.metric = Some(on(&metric.map));
        }
        open(&plan.subs, &mut reader.subs, on, columns)?;
    }
    Ok(())
}

/// Makes the scripts of `aggs`, resolved as `plans`, ready to run on the shard of `ctx`.
///
/// # Errors
///
/// Those of the scripts.
pub fn attach(aggs: &[Agg], plans: &mut [Plan], ctx: &Context<'_>) -> Result<(), IndexError> {
    for (agg, plan) in aggs.iter().zip(plans) {
        if let (Some(computed), Some(taken)) = (&mut plan.computed, &agg.source.derived) {
            computed.derived = OnShard::of(ctx, &taken.path)?;
            computed.script = computed.derived.as_ref().map(OnShard::script);
        }
        if let (Some(computed), Some(script)) = (&mut plan.computed, &agg.source.script) {
            let script = Scripted::on(ctx, script, For::Values)?;
            if script.needs_score() && computed.scoring == Scoring::Refused {
                return Err(IndexError::illegal_argument(
                    "[sources] cannot access _score",
                ));
            }
            computed.script = Some(script);
        }
        if let AggKind::Scripted(asked) = &agg.kind {
            plan.metric = Some(Arc::new(asked.on(&agg.name, ctx)?));
        }
        attach(&agg.subs, &mut plan.subs, ctx)?;
    }
    Ok(())
}

/// Whether a script of `plans` asks for the score of a document.
#[must_use]
pub fn needs_score(plans: &[Plan]) -> bool {
    plans.iter().any(|plan| {
        let script = plan.computed.as_ref();
        let script = script.filter(|of| of.scoring == Scoring::Real);
        let script = script.and_then(|of| of.script.as_ref());
        let map = plan.metric.as_ref().map(|metric| &metric.map);
        script.into_iter().chain(map).any(Scripted::needs_score) || needs_score(&plan.subs)
    })
}

/// Gives the scripts of `readers` the scores of the next block of documents.
pub fn mark(readers: &mut [Reader], scored: &Arc<Scored>) {
    for reader in readers {
        if reader.computed.is_some() || reader.metric.is_some() {
            reader.scored = Some(Arc::clone(scored));
        }
        mark(&mut reader.subs, scored);
    }
}

impl Reader {
    /// The score of `doc` for the script `on` it.
    pub(super) fn score(&self, on: &OnSegment, doc: DocId) -> f64 {
        // Whatever no query scored has 1.
        let found = self.scored.as_ref().and_then(|scored| {
            let place = scored.docs.binary_search(&on.document(doc)).ok()?;
            scored.scores.get(place)
        });
        found.map_or(1.0, |score| f64::from(*score))
    }
}

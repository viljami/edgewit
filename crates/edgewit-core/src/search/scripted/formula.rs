//! A script in the language `expression` on a shard: where the numbers come from that its names stand for.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use std::sync::Arc;

use edgewit_expression::{
    Expression,
    variable::{Part, parts},
};
use edgewit_painless::value::{Object, Value};

use super::{
    live::Segment,
    read::{self, Read},
};
use crate::{
    error::{ErrorKind, IndexError, Thrown},
    fields::{self, ID, INDEX, SEQ_NO},
    mapping::{FieldType, Mappings},
    moment::Unit,
    painless::{Definition, For, failed_expression, node},
    search::derived,
};

/// A script whose names are known.
#[derive(Debug)]
pub(super) struct Formula {
    expression: Arc<Expression>,
    /// One for each of its names.
    sources: Vec<Source>,
}

#[derive(Debug)]
enum Source {
    Given(f64),
    Score,
    /// The value of the field that an aggregation gives.
    Value,
    Field(String, Read),
}

/// What is wrong with a name, and at which of its characters.
type Wrong = (IndexError, usize);

/// What a formula gets besides the document.
#[derive(Debug, Clone, Copy)]
pub(super) struct Given {
    pub(super) score: f64,
    pub(super) value: f64,
}

impl Formula {
    /// The script of `definition`, which reads as `expression`, for `context` on fields of `mappings`.
    ///
    /// # Errors
    ///
    /// 400 `script_exception` for a name that stands for nothing.
    pub(super) fn new(
        expression: Arc<Expression>,
        (definition, context): (&Definition, For),
        mappings: &Mappings,
    ) -> Result<Self, IndexError> {
        let params = node(definition.params())?;
        let params = params.fields().unwrap_or_default();
        let has_score = matches!(
            context,
            For::Filter | For::Score | For::NumberSort | For::Values
        );
        let is_scored = matches!(context, For::Score | For::Values);
        let has_value = has_score && context != For::NumberSort;
        let source = |name: &String| {
            let param = params.iter().rfind(|param| param.name == *name);
            match name.as_str() {
                "_score" if is_scored => Ok(Source::Score),
                "_value" if context == For::Values => Ok(Source::Value),
                // Nobody sets them for the others.
                "_score" if has_score => Ok(Source::Given(0.0)),
                "_value" if has_value => Ok(Source::Given(0.0)),
                _ => match param {
                    Some(param) => param
                        .value
                        .to_value()
                        .as_f64()
                        .map(Source::Given)
                        .ok_or_else(|| {
                            let why = format!("Parameter [{name}] must be a numeric type");
                            (IndexError::parse(why), 0)
                        }),
                    None => field(mappings, name),
                },
            }
            .map_err(|(why, at)| {
                let source = definition.text().map_or("", |(source, _)| source);
                failed_expression("link error", source, (name, at), why)
            })
        };
        let sources = expression.variables().iter().map(source);
        Ok(Self {
            sources: sources.collect::<Result<_, _>>()?,
            expression,
        })
    }

    pub(super) fn needs_score(&self) -> bool {
        self.has(|source| matches!(source, Source::Score))
    }

    /// Whether it looks at the value of a field that an aggregation gives.
    pub(super) fn needs_value(&self) -> bool {
        self.has(|source| matches!(source, Source::Value))
    }

    fn has(&self, is_it: impl Fn(&Source) -> bool) -> bool {
        self.sources.iter().any(is_it)
    }

    /// What it gives for the current document of `segment`.
    ///
    /// # Errors
    ///
    /// Those of reading the index.
    pub(super) fn run(&self, segment: &Segment, given: Given) -> Result<f64, IndexError> {
        self.expression.run(&|at| match &self.sources[at] {
            Source::Given(number) => Ok(*number),
            Source::Score => Ok(given.score),
            Source::Value => Ok(given.value),
            Source::Field(name, read) => segment.number(name, *read),
        })
    }
}

/// `value`, one of a field in an aggregation, as a number: 0 without a field.
///
/// # Errors
///
/// `general_script_exception` for a text.
pub(super) fn number(value: &Value) -> Result<f64, IndexError> {
    let millis = match value {
        Value::Object(object) => match &**object {
            Object::Time(time) => time.millis(),
            _ => None,
        },
        Value::Bool(flag) => Some(i64::from(*flag)),
        Value::Null => Some(0),
        _ => None,
    };
    let millis = millis.map(Value::Long);
    millis.as_ref().unwrap_or(value).as_double().ok_or_else(|| {
        IndexError::of(
            ErrorKind::Thrown(Thrown::of("GeneralScriptException")),
            "Cannot use expression with text variable",
        )
    })
}

/// The field of the document that `name` reads, such as `doc['price'].value`.
fn field(mappings: &Mappings, name: &str) -> Result<Source, Wrong> {
    let parse = |why: String, at| Err((IndexError::parse(why), at));
    let refused = |why: String| Err((IndexError::illegal_argument(why), 0));
    let parts = parts(name);
    match parts.first() {
        Some(Part::Member(first)) if first == "doc" => {}
        Some(Part::Member(first) | Part::Method(first)) => {
            return parse(format!("Unknown variable [{first}]"), 0);
        }
        _ => return parse(format!("Unknown variable [{name}]"), 0),
    }
    let Some(Part::Key(path)) = parts.get(1) else {
        let why = "Variable 'doc' must be used with a specific field like: doc['myfield']";
        return parse(why.to_owned(), 3);
    };
    let value = Part::Member("value".to_owned());
    let (member, is_date) = match &parts[2..] {
        [] => (&value, false),
        [Part::Key(_) | Part::Index(_)] => {
            let why = "Only member variables or member methods may be accessed on a field when not accessing the field directly";
            return refused(why.to_owned());
        }
        [member] => (member, false),
        [
            Part::Member(date) | Part::Method(date),
            member @ (Part::Member(_) | Part::Method(_)),
        ] if date == "date" || date == "getDate" => (member, true),
        _ => {
            return refused(format!(
                "Variable [{name}] does not follow an allowed format of either doc['field'] or doc['field'].method()"
            ));
        }
    };
    let holds = holds(mappings, path)?;
    let (read, kind) = match holds {
        Holds::Numbers => (read::of_number(member), "numeric field"),
        Holds::Dates if is_date => (read::of_date_object(member), "date object on field"),
        Holds::Dates => (read::of_date(member), "date field"),
        Holds::Places => (read::of_place(member), "geo field"),
    };
    let Some(read) = read else {
        let (what, member) = match member {
            Part::Method(member) => ("method", member),
            Part::Member(member) | Part::Key(member) | Part::Index(member) => ("variable", member),
        };
        return refused(format!(
            "Member {what} [{member}] does not exist for {kind} [{path}]."
        ));
    };
    Ok(Source::Field(path.clone(), read))
}

/// What a field has of which a formula can make a number.
enum Holds {
    Numbers,
    Dates,
    Places,
}

fn holds(mappings: &Mappings, name: &str) -> Result<Holds, Wrong> {
    let other = || {
        let why = format!("Field [{name}] must be numeric, date, or geopoint");
        (IndexError::parse(why), 5)
    };
    match name {
        SEQ_NO => return Ok(Holds::Numbers),
        ID | INDEX => return Err(other()),
        "_doc_count" => return Err((fields::no_fielddata(name, name), 0)),
        _ => {}
    }
    let field = fields::with_doc_values(mappings, name).map_err(|why| (why, 0))?;
    let derived = derived::in_scripts(mappings, name).map_err(|why| (why, 0))?;
    let field = match field.or(derived.as_ref()) {
        None | Some(FieldType::Object(_)) => {
            let why = format!("Field [{name}] does not exist in mappings");
            return Err((IndexError::parse(why), 5));
        }
        Some(field) => field,
    };
    if Unit::of(field).is_some() {
        return Ok(Holds::Dates);
    }
    match field {
        FieldType::GeoPoint => Ok(Holds::Places),
        FieldType::Long
        | FieldType::Integer
        | FieldType::Short
        | FieldType::Byte
        | FieldType::Double
        | FieldType::Float
        | FieldType::HalfFloat
        | FieldType::ScaledFloat(_)
        | FieldType::UnsignedLong
        | FieldType::Boolean => Ok(Holds::Numbers),
        _ => Err(other()),
    }
}

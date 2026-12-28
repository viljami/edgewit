//! What each function takes and gives: the signatures, written as the plugin's errors list them, decide which a call
//! meets and the types its arguments are turned into.

use super::{
    Dialect, dates,
    eval::{Bad, Context},
    json, lists, math, numbers, text,
    value::Val,
    words,
};
use crate::{
    mapping::FieldType,
    sql::kind::{Kind, distance},
};

pub const STRING: &str = "{[STRING]}";
pub const NUMBER: &str = "{[BYTE],[SHORT],[INTEGER],[LONG],[FLOAT],[DOUBLE]}";
pub const NUMBERS: &str =
    "{[BYTE,BYTE],[SHORT,SHORT],[INTEGER,INTEGER],[LONG,LONG],[FLOAT,FLOAT],[DOUBLE,DOUBLE]}";
/// The signatures of a function of two values that compare.
pub const COMPARED: &str = "{[BYTE,BYTE],[SHORT,SHORT],[INTEGER,INTEGER],[LONG,LONG],[FLOAT,FLOAT],[DOUBLE,DOUBLE],\
                            [STRING,STRING],[BOOLEAN,BOOLEAN],[DATE,DATE],[TIME,TIME],[TIMESTAMP,TIMESTAMP],\
                            [INTERVAL,INTERVAL],[IP,IP],[GEO_POINT,GEO_POINT],[BINARY,BINARY],[STRUCT,STRUCT],\
                            [ARRAY,ARRAY]}";

/// Computes a function on arguments of the types it takes, none of them `NULL`.
pub type Run = fn(&Context, &[Val]) -> Result<Val, Bad>;

/// A function: its names, its signatures, the type of its values and how it is computed.
#[derive(Debug)]
pub struct Function {
    names: &'static [&'static str],
    pub takes: &'static str,
    gives: Gives,
    pub run: Run,
    /// Whether it is computed with `NULL` too, where another function is `NULL`.
    pub sees_null: bool,
}

/// The type of a function's values, from those of its arguments.
#[derive(Debug, Clone, Copy)]
pub enum Gives {
    Integer,
    Long,
    Float,
    Double,
    Text,
    Boolean,
    /// A list of texts.
    Texts,
    /// A value of the list that is the first argument, or with a third argument several.
    Element,
    /// The type of the largest argument: the widest number, or one that is no number.
    Largest,
    /// The type of the least: the widest number where one is.
    Least,
    Date,
    Time,
    Timestamp,
    /// The type of the arguments.
    Argument,
    /// That, a whole number in PPL a `long`: of a sum or a product.
    Sum,
    /// A `long` in SQL, in PPL the type of the argument.
    Whole,
    /// That for a whole number, and a `double` for another.
    Rounded,
    /// An `integer` in SQL, in PPL the type of the argument.
    Sign,
    /// A `long` without an argument, the seconds now, else a `double`.
    Epoch,
    /// A timestamp, or text by a pattern.
    FromEpoch,
    /// A date moved by days a date in SQL, else a timestamp.
    Moved,
    /// A time of day moved by another a time, else a timestamp.
    Clocked,
}

impl Function {
    pub const fn new(
        names: &'static [&'static str],
        takes: &'static str,
        gives: Gives,
        run: Run,
    ) -> Self {
        Self {
            names,
            takes,
            gives,
            run,
            sees_null: false,
        }
    }

    /// The function, computed also where an argument is `NULL`.
    pub const fn with_nulls(self) -> Self {
        Self {
            sees_null: true,
            ..self
        }
    }

    /// The function that `name`, in lower case, names in `dialect`.
    pub fn named(name: &str, dialect: Dialect) -> Option<&'static Self> {
        let ppl: &[&[Self]] = match dialect {
            Dialect::Ppl => &[
                lists::FUNCTIONS,
                json::FUNCTIONS,
                words::FUNCTIONS,
                numbers::FUNCTIONS,
            ],
            Dialect::Sql => &[],
        };
        let both = [
            math::FUNCTIONS,
            text::FUNCTIONS,
            dates::FUNCTIONS,
            dates::sums::FUNCTIONS,
        ];
        ppl.iter()
            .copied()
            .chain(both)
            .flatten()
            .find(|function| function.names.contains(&name))
    }

    /// The type of the values of a call in `dialect` whose arguments are of the types `args`.
    pub fn kind(&self, dialect: Dialect, args: &[Kind]) -> Kind {
        let first = || args.first().cloned().unwrap_or(Kind::Undefined);
        let sql = dialect == Dialect::Sql;
        let long_if = |is_long: bool, other: Kind| {
            if is_long {
                FieldType::Long.into()
            } else {
                other
            }
        };
        match self.gives {
            Gives::Integer => FieldType::Integer.into(),
            Gives::Long => FieldType::Long.into(),
            Gives::Float => FieldType::Float.into(),
            Gives::Double => FieldType::Double.into(),
            Gives::Text => FieldType::Keyword.into(),
            Gives::Boolean => FieldType::Boolean.into(),
            Gives::Texts => Kind::list(FieldType::Keyword),
            Gives::Element if args.len() == 2 => first().element(),
            Gives::Largest => largest(args),
            Gives::Least => widest(args),
            Gives::Date => Kind::Date,
            Gives::Time => Kind::Time,
            Gives::Sum => long_if(!sql && first().is_whole(), first()),
            Gives::Whole => long_if(sql, first()),
            Gives::Rounded if sql => long_if(first().is_whole(), FieldType::Double.into()),
            Gives::Sign if sql => FieldType::Integer.into(),
            Gives::Argument | Gives::Element | Gives::Rounded | Gives::Sign => first(),
            Gives::Epoch => long_if(args.is_empty(), FieldType::Double.into()),
            Gives::FromEpoch if args.len() == 2 => FieldType::Keyword.into(),
            Gives::Moved if first() == Kind::Date && args.get(1).is_some_and(Kind::is_whole) => {
                Kind::Date
            }
            Gives::Clocked if first() == Kind::Time => Kind::Time,
            Gives::Timestamp | Gives::FromEpoch | Gives::Moved | Gives::Clocked => Kind::TIMESTAMP,
        }
    }
}

/// The widest number of `kinds`, else the first.
fn widest(kinds: &[Kind]) -> Kind {
    let widest = kinds.iter().rev().max_by_key(|kind| kind.rank());
    widest.cloned().unwrap_or(Kind::Undefined)
}

/// The type of the largest value of `kinds`, where anything is larger than a number: a text where several types may be,
/// but `true` beside numbers stays one.
fn largest(kinds: &[Kind]) -> Kind {
    let mut others = kinds.iter().filter(|kind| kind.rank().is_none());
    match others.next() {
        None => widest(kinds),
        Some(first) if kinds.iter().all(|kind| kind == first) => first.clone(),
        Some(first) if *first == FieldType::Boolean && others.all(|kind| kind == first) => {
            FieldType::Boolean.into()
        }
        Some(_) => FieldType::Keyword.into(),
    }
}

/// The signature of `takes` that arguments of the types `got` meet with the least change, the first of several; `None`
/// when they meet none.
pub fn resolve(takes: &'static str, got: &[Kind]) -> Option<Vec<&'static str>> {
    let mut best: Option<(usize, Vec<&'static str>)> = None;
    for wanted in signatures(takes, got.len()) {
        if wanted.len() != got.len() {
            continue;
        }
        let far = wanted
            .iter()
            .zip(got)
            .map(|(wanted, got)| distance(got.core(), wanted))
            .sum::<Option<usize>>();
        if let Some(far) = far
            && best.as_ref().is_none_or(|(least, _)| far < *least)
        {
            best = Some((far, wanted));
        }
    }
    best.map(|(_, wanted)| wanted)
}

/// The signatures `takes` lists, one that ends in `...` with its last type repeated to `count` types.
fn signatures(takes: &'static str, count: usize) -> impl Iterator<Item = Vec<&'static str>> {
    let inner = takes.trim_start_matches("{[").trim_end_matches("]}");
    inner
        .split("],[")
        .flat_map(|some| some.split("]|["))
        .map(move |signature| {
            if signature.is_empty() {
                return Vec::new();
            }
            let mut types: Vec<&'static str> = signature.split(',').collect();
            if let Some(repeated) = types.last().and_then(|last| last.strip_suffix("...")) {
                types.pop();
                types.resize(count.max(types.len() + 1), repeated);
            }
            types
        })
}

#[cfg(test)]
mod tests;

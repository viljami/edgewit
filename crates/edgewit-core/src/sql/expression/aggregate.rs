//! Aggregates (ADR 0047, ADR 0239): which there are in each language, what they take, and the type of their values.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/aggregations/>

use super::{Bound, Dialect, Expr, bind, bind::Fields, eval::Bad, signature::resolve};
use crate::{
    mapping::FieldType,
    sql::{SqlError, filter::asked, kind::Kind, rows::MATCHED},
};

/// An aggregate as written: `count(*)`, `avg(n + 1)`, `count(DISTINCT k) FILTER(WHERE n > 1)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aggregate {
    pub function: Function,
    /// What it is of, or `None` for the rows: `count(*)`.
    pub argument: Option<Expr>,
    pub distinct: bool,
    /// The condition of the rows it is of.
    pub filter: Option<Expr>,
    /// What tells the earliest and the latest row.
    pub time: Option<Expr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Count,
    Sum,
    Avg,
    Min,
    Max,
    VarPop,
    VarSamp,
    StddevPop,
    StddevSamp,
    /// The percent.
    Percentile(Percent),
    First,
    Last,
    /// The first 100 values, as texts.
    List,
    /// Each value once, as texts, in order.
    Values,
    /// The value of the row with the earliest time.
    Earliest,
    /// That of the row with the latest one.
    Latest,
    /// How many rows there are up to this one.
    RowNumber,
}

/// The field that has the time of a row where none is named.
pub const TIME: &str = "@timestamp";

/// A part of a hundred, by its bits, so that it is the same as another or not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Percent(u64);

impl Percent {
    /// `percent` of a hundred, `None` where it is no part of it.
    #[must_use]
    pub fn new(percent: f64) -> Option<Self> {
        (0.0..=100.0)
            .contains(&percent)
            .then(|| Self(percent.to_bits()))
    }

    #[must_use]
    pub fn value(self) -> f64 {
        f64::from_bits(self.0)
    }
}

impl Function {
    /// Whether PPL's `eventstats` has the function.
    #[must_use]
    pub fn is_of_window(self) -> bool {
        !matches!(
            self,
            Self::Percentile(_) | Self::First | Self::Last | Self::List | Self::Values
        )
    }

    /// The function that `name` names in `dialect`, and whether it is of each value once. A percentile is the median
    /// until its percent is read.
    #[must_use]
    pub fn named(name: &str, dialect: Dialect) -> Option<(Self, bool)> {
        let sql = dialect == Dialect::Sql;
        let function = match name.to_ascii_lowercase().as_str() {
            "count" => Self::Count,
            "sum" => Self::Sum,
            "avg" => Self::Avg,
            "min" => Self::Min,
            "max" => Self::Max,
            "var_pop" => Self::VarPop,
            "var_samp" => Self::VarSamp,
            "stddev_pop" => Self::StddevPop,
            "stddev_samp" => Self::StddevSamp,
            "variance" if sql => Self::VarPop,
            "std" | "stddev" if sql => Self::StddevPop,
            "percentile" | "percentile_approx" => Self::Percentile(Percent(50_f64.to_bits())),
            "median" if !sql => Self::Percentile(Percent(50_f64.to_bits())),
            "c" if !sql => Self::Count,
            "dc" | "distinct_count" | "distinct_count_approx" if !sql => {
                return Some((Self::Count, true));
            }
            "first" if !sql => Self::First,
            "last" if !sql => Self::Last,
            "list" if !sql => Self::List,
            "values" if !sql => Self::Values,
            "earliest" if !sql => Self::Earliest,
            "latest" if !sql => Self::Latest,
            "row_number" if !sql => Self::RowNumber,
            _ => return None,
        };
        Some((function, false))
    }

    /// The function's name in the plugin's errors.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Count => "count",
            Self::Sum => "sum",
            Self::Avg => "avg",
            Self::Min => "min",
            Self::Max => "max",
            Self::VarPop => "var_pop",
            Self::VarSamp => "var_samp",
            Self::StddevPop => "stddev_pop",
            Self::StddevSamp => "stddev_samp",
            Self::Percentile(_) => "percentile_approx",
            Self::First => "first",
            Self::Last => "last",
            Self::List => "list",
            Self::Values => "values",
            Self::Earliest => "earliest",
            Self::Latest => "latest",
            Self::RowNumber => "row_number",
        }
    }

    /// The types it takes in SQL, or `None` for any.
    fn takes(self) -> Option<&'static str> {
        Some(match self {
            Self::Sum => "{[INTEGER],[LONG],[FLOAT],[DOUBLE]}",
            Self::Avg => "{[DOUBLE],[DATE],[TIME],[TIMESTAMP]}",
            Self::Min | Self::Max => {
                "{[INTEGER],[LONG],[FLOAT],[DOUBLE],[STRING],[DATE],[TIME],[TIMESTAMP]}"
            }
            Self::VarPop | Self::VarSamp | Self::StddevPop | Self::StddevSamp => "{[DOUBLE]}",
            Self::Percentile(_) => {
                "{[INTEGER,DOUBLE],[INTEGER,DOUBLE,DOUBLE],[LONG,DOUBLE],[LONG,DOUBLE,DOUBLE],[FLOAT,DOUBLE],\
                 [FLOAT,DOUBLE,DOUBLE],[DOUBLE,DOUBLE],[DOUBLE,DOUBLE,DOUBLE]}"
            }
            Self::Count
            | Self::First
            | Self::Last
            | Self::List
            | Self::Values
            | Self::Earliest
            | Self::Latest
            | Self::RowNumber => return None,
        })
    }

    /// Whether it computes with numbers only.
    fn is_numeric(self) -> bool {
        !matches!(
            self,
            Self::Count
                | Self::Min
                | Self::Max
                | Self::First
                | Self::Last
                | Self::List
                | Self::Values
                | Self::Earliest
                | Self::Latest
                | Self::RowNumber
        )
    }

    /// The type of its values in `dialect` of an argument of the type `of`.
    fn kind(self, dialect: Dialect, of: &Kind) -> Result<Kind, SqlError> {
        let got = of.core();
        if dialect == Dialect::Sql {
            let mut given = vec![of.clone()];
            if matches!(self, Self::Percentile(_)) {
                given.push(FieldType::Double.into());
            }
            if let Some(takes) = self.takes()
                && (of.is_string() && self.is_numeric() || resolve(takes, &given).is_none())
            {
                let name = self.name();
                let got: Vec<&str> = given.iter().map(Kind::core).collect();
                let got = got.join(",");
                let message = format!("{name} function expected {takes}, but got [{got}]");
                return Err(Bad::evaluation(message).error(dialect));
            }
        } else if self.is_numeric() && of.rank().is_none() && !matches!(got, "STRING" | "UNDEFINED")
        {
            let message = format!(
                "Aggregation function {} expects field type {{[INTEGER]|[DOUBLE]}}, but got [{got}]",
                self.name().to_ascii_uppercase()
            );
            return Err(Bad::evaluation(message).error(dialect));
        }
        let whole = || of.is_whole() || *of == Kind::Undefined;
        Ok(match self {
            Self::Count | Self::RowNumber => FieldType::Long.into(),
            Self::Sum if dialect == Dialect::Ppl && whole() => FieldType::Long.into(),
            Self::Sum if *of == Kind::Undefined => FieldType::Integer.into(),
            Self::Sum if dialect == Dialect::Sql => of.clone(),
            Self::Avg if of.is_temporal() => of.clone(),
            Self::Sum
            | Self::Avg
            | Self::VarPop
            | Self::VarSamp
            | Self::StddevPop
            | Self::StddevSamp => FieldType::Double.into(),
            Self::Percentile(_) if of.is_string() => FieldType::Double.into(),
            Self::Min
            | Self::Max
            | Self::Percentile(_)
            | Self::First
            | Self::Last
            | Self::Earliest
            | Self::Latest => of.clone(),
            Self::List | Self::Values => Kind::list(FieldType::Keyword),
        })
    }
}

/// Whether `time` is the field that stands where none is named.
fn is_default(time: &Expr) -> bool {
    matches!(time, Expr::Field(name) if name == TIME)
}

/// The error of an `earliest` or a `latest` of rows without a time.
fn no_time() -> SqlError {
    crate::ppl::illegal(
        "Default @timestamp field not found. Please specify a time field explicitly.",
    )
}

impl Aggregate {
    /// The error for `missing`, a field that the rows do not have, where the aggregate reads it without naming it.
    #[must_use]
    pub fn unnamed(&self, missing: &str) -> Option<SqlError> {
        let is_asked = missing == TIME && self.time.as_ref().is_some_and(is_default);
        is_asked.then(no_time)
    }
}

/// An aggregate typed on the fields of an index, ready to run.
#[derive(Debug, Clone)]
pub struct Call {
    pub aggregate: Aggregate,
    pub argument: Option<Bound>,
    pub filter: Option<Bound>,
    pub time: Option<Bound>,
    pub kind: Kind,
    /// Whether the sum of no value is 0, and not `NULL`.
    pub is_zero: bool,
}

impl Call {
    /// `aggregate` in `dialect` on fields with the types `field` gives.
    ///
    /// # Errors
    ///
    /// What `field` answers for a field, and an argument of a type that the function does not take.
    pub fn new(aggregate: Aggregate, dialect: Dialect, field: Fields) -> Result<Self, SqlError> {
        let bound = |expr: &Option<Expr>| {
            expr.as_ref()
                .map(|expr| bind(expr, dialect, field))
                .transpose()
        };
        let argument = bound(&aggregate.argument)?;
        let of = argument
            .as_ref()
            .map_or(Kind::Undefined, |argument| argument.kind.clone());
        Ok(Self {
            kind: aggregate.function.kind(dialect, &of)?,
            filter: match &aggregate.filter {
                // Only the hits of an index tell what finds them.
                Some(filter) if filter.searches() && field(MATCHED).is_ok() => {
                    Some(bind(&asked(filter), dialect, field)?)
                }
                filter => bound(filter)?,
            },
            time: match &aggregate.time {
                Some(time) if is_default(time) && field(TIME).is_err() => return Err(no_time()),
                time => bound(time)?,
            },
            argument,
            aggregate,
            is_zero: true,
        })
    }
}

#[cfg(test)]
mod tests;

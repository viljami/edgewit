//! The commands of a PPL query (ADR 0048, ADR 0050, ADR 0408, ADR 0409, ADR 0414).
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/index/>

use std::fmt::{self, Display, Formatter};

use super::{made::Made, parser::Query};
use crate::sql::{
    expression::{Expr, Function, Step, Unit},
    grouped::running::Frame,
    parser::{Order, Select},
};

mod asked;
mod found;
mod learn;
pub mod named;
mod outside;
mod rest;

pub use asked::AROUND;
pub use found::{Graph, Patterns, Start};
pub use learn::{Action, Learn};
pub use outside::{Outside, Own};
pub use rest::Rest;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// `makeresults`: rows that are in no index.
    Make(Box<Made>),
    /// `describe a`: the fields of an index.
    Describe(String),
    /// `rest '/_cluster/health'`: the health of the cluster, as a text.
    Rest(Rest),
    /// `show datasources`: what else there is to read than indices.
    Sources,
    /// `source = prom.query_range('up', 1, 2, '14s')`: what a data source is asked in its own language.
    Outside(Outside),
    Where(Expr),
    /// `fields [+] a, b*` keeps the fields, `fields - a, b*` drops them; also `table`.
    Fields {
        exclude: bool,
        names: Vec<String>,
    },
    Sort(Vec<Order>),
    /// `reverse`: the rows in the opposite of the order that was asked for.
    Reverse,
    Head {
        count: u64,
        from: u64,
    },
    /// `rename a as b, c* as d*`.
    Rename(Vec<(String, String)>),
    /// `stats count() as c, avg(n) by span(ts, 1h), k`, as the statement its groups are of.
    Stats(Box<Select>),
    /// `eventstats count() as c by k`: the values of the group that each row is in, beside its own.
    Eventstats(Box<Select>),
    Streamstats(Box<Stream>),
    Bin(Bin),
    /// What `chart` and `timechart` make of the rows of the `stats` that they start with.
    Pivot(Pivot),
    /// `expand l [as m]`, and `mvexpand l [limit=2]` with `is_lenient` set, which leaves what is no list: a row for each value.
    Expand {
        field: String,
        name: String,
        most: Option<usize>,
        is_lenient: bool,
    },
    /// `mvcombine a`: the values of `a` in the rows that are the same but for them, as a list.
    Combine(String),
    /// `nomv a`: the texts of a list as one, a line for each.
    Lines(String),
    /// `eval a = n + 1, b = upper(k)`: each field and its expression, in order.
    Eval(Vec<(String, Expr)>),
    Convert(Convert),
    Patterns(Box<Patterns>),
    Graph(Box<Graph>),
    /// `kmeans`, `ad` and `ml`.
    Learn(Box<Learn>),
    /// `spath input=j [output=o]`: each value in a JSON text by its path, as an object.
    Spath {
        input: String,
        output: String,
    },
    Foreach(Box<Foreach>),
    Series(Series),
    Timewrap(Timewrap),
    /// `dedup [count] a, b [keepempty=true] [consecutive=true]`.
    Dedup {
        count: u64,
        fields: Vec<String>,
        keepempty: bool,
        consecutive: bool,
    },
    /// `top [count] a, b [by c]`, or `rare` with `rare` set: the most (or least) common values and their counts.
    Top {
        rare: bool,
        count: u64,
        fields: Vec<String>,
        by: Vec<String>,
    },
    /// `regex a = 'pattern'` keeps the rows whose text the pattern finds, `!=` those it does not.
    Regex {
        field: String,
        pattern: String,
        is_kept: bool,
    },
    /// `parse a '(?<b>\w+).*'` and `grok a '%{WORD:b}'`.
    Parse {
        source: Expr,
        pattern: String,
        is_grok: bool,
    },
    Rex(Rex),
    /// `replace 'a' with 'b', 'c*' with '*' in k, t`.
    Replace {
        pairs: Vec<(String, String)>,
        fields: Vec<String>,
    },
    Fillnull(Fill),
    /// `trendline [sort [+|-] a] sma(3, n) as b wma(2, n)`, whose `sort` is a command of its own.
    Trendline {
        sort: Option<Order>,
        trends: Vec<Trend>,
    },
    Totals(Totals),
    /// `flatten o [as (a, b)]`: the fields in an object as fields of their own.
    Flatten {
        field: String,
        aliases: Option<Vec<String>>,
    },
    /// `transpose [5] [column_name='column']`: a row for each column, a column for each row.
    Transpose {
        rows: u64,
        column: String,
    },
    /// `append [source=b | ...]`: the rows of another search after these, `None` for one without a source.
    Append(Option<Box<Query>>),
    /// `appendcol [override=true] [stats count()]`: the columns of another search beside these, row by row, in place of
    /// those with the same names where `replaces` is set.
    AppendColumns {
        replaces: bool,
        search: Box<Query>,
    },
    /// `appendpipe [stats count()]`: what the commands make of the rows, after them.
    AppendPipe(Vec<Self>),
    /// `multisearch [source=a] [source=b]`: the rows of all, the newest first where they have an `@timestamp`.
    Multisearch(Vec<Query>),
    /// `union [maxout=3] a, [source=b]`: the rows of all after these, of types that hold them.
    Union {
        searches: Vec<Query>,
        most: Option<u64>,
    },
    Join(Box<Join>),
    Lookup(Box<Lookup>),
}

/// `streamstats [current=true] [window=0] [global=true] [reset_before=(n > 1)] [reset_after=(n > 2)] sum(n) as s by k`.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub select: Select,
    pub frame: Frame,
    /// The condition of the rows that start anew, and of those that the next row starts anew after.
    pub before: Option<Expr>,
    pub after: Option<Expr>,
}

/// `bin n [span=10] [minspan=5] [bins=3] [start=0] [end=100] [aligntime='@d+3h'] [as m]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Bin {
    pub field: String,
    pub name: String,
    pub width: Width,
    pub align: Option<String>,
}

/// How wide the ranges of a `bin` are.
#[derive(Debug, Clone, PartialEq)]
pub enum Width {
    /// As wide as the power of ten below the difference of the least and the greatest value.
    Default,
    /// As written: `10`, `2.5`, `1h` or `2log10`.
    Span(String),
    /// At least so wide.
    Least(f64),
    /// So wide that there are no more ranges than these.
    Count(u32),
    /// As wide as the power of ten below the difference of the two, or of the values where they go further.
    Ends(Option<f64>, Option<f64>),
}

impl Display for Width {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Self::Default => f.write_str("default"),
            Self::Span(text) => write!(f, "span={text}"),
            Self::Least(least) => write!(f, "minspan={least}"),
            Self::Count(count) => write!(f, "bins={count}"),
            Self::Ends(start, end) => {
                let ends = [("start", start), ("end", end)].into_iter();
                let written = ends.filter_map(|(name, end)| Some(format!("{name}={}", (*end)?)));
                f.write_str(&written.collect::<Vec<_>>().join(" "))
            }
        }
    }
}

/// The columns that a chart keeps of a table of a row, a column and a value.
#[derive(Debug, Clone, PartialEq)]
pub struct Pivot {
    /// `None` where there is only a row and a value.
    pub split: Option<Split>,
    /// Of a `per_second` and its like: how many seconds it counts for, and the step of the rows.
    pub rate: Option<(f64, Step)>,
}

/// Which columns a chart shows by their names.
#[derive(Debug, Clone, PartialEq)]
pub struct Split {
    /// How the values of the columns that are left out go together.
    pub function: Function,
    /// How many columns are shown, 0 for all as they are.
    pub limit: i64,
    /// Whether they are those with the least sums.
    pub is_bottom: bool,
    /// What the other columns are called, `None` to leave them out.
    pub other: Option<String>,
    /// What the column of the rows without one is called, `None` to leave it out.
    pub null: Option<String>,
}

/// `convert [timeformat="%Y"] num(a) as b, ctime(c)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Convert {
    pub format: Option<String>,
    pub each: Vec<Conversion>,
}

/// `num(a) [as b]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    pub to: To,
    pub field: String,
    pub name: Option<String>,
}

/// The functions of `convert`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    Mstime,
    Ctime,
    Dur2sec,
    Num,
    Memk,
    Auto,
    /// `none`: the value as it is.
    Same,
    Mktime,
    Rmcomma,
    Rmunit,
}

impl To {
    /// All, in the order that the error of an unknown one lists them.
    pub const ALL: [Self; 10] = [
        Self::Mstime,
        Self::Ctime,
        Self::Dur2sec,
        Self::Num,
        Self::Memk,
        Self::Auto,
        Self::Same,
        Self::Mktime,
        Self::Rmcomma,
        Self::Rmunit,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Mstime => "mstime",
            Self::Ctime => "ctime",
            Self::Dur2sec => "dur2sec",
            Self::Num => "num",
            Self::Memk => "memk",
            Self::Auto => "auto",
            Self::Same => "none",
            Self::Mktime => "mktime",
            Self::Rmcomma => "rmcomma",
            Self::Rmunit => "rmunit",
        }
    }
}

/// `foreach [mode=multifield] a* b [eval <<FIELD>> = <<FIELD>> * 2]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Foreach {
    pub over: Over,
    /// Other names for what `<<FIELD>>` and its like stand for, by those.
    pub names: Vec<(String, String)>,
    pub eval: Vec<(String, Expr)>,
}

/// What a `foreach` goes through.
#[derive(Debug, Clone, PartialEq)]
pub enum Over {
    /// The fields that names and patterns name.
    Fields(Vec<String>),
    /// The values of a list.
    List(Expr),
    /// The values of a JSON text.
    Json(Expr),
    /// Those of either, or of the first list of the rows.
    Any(Option<Expr>),
}

/// `xyseries [sep=": "] [format="$AGG$: $VAL$"] a b in ("x", "y") c, d`: a row for each `a`, a column for each value of `b`
/// that is named and each of the last fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    pub row: String,
    pub column: String,
    pub shown: Vec<String>,
    pub values: Vec<String>,
    /// How a column is called.
    pub format: String,
}

/// `timewrap 2d`: the periods of the first column, which has times, over one another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Timewrap {
    pub count: i64,
    pub unit: Unit,
    /// Whether a period is called `s1` instead of `1day_before`.
    pub is_short: bool,
    /// The second that the periods are counted back from, `None` for now.
    pub reference: Option<i64>,
}

/// `left join left=l right=r on l.a = r.b c`.
#[derive(Debug, Clone, PartialEq)]
pub struct Join {
    pub search: Query,
    /// What the rows so far, and those of the search, are called in names.
    pub left: Option<String>,
    pub right: Option<String>,
    pub kept: Kept,
    /// The most rows of the search with the same values that a row meets.
    pub most: Option<u64>,
    pub on: On,
}

/// The rows that a join keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    /// Each row with each row of the search that it meets.
    Pairs,
    /// Those, and the rows that meet none.
    Left,
    /// Those of `Pairs`, and the rows of the search that meet none.
    Right,
    /// Those of `Pairs`, and the rows of both that meet none.
    Full,
    /// The rows that meet one, alone.
    Matched,
    /// The rows that meet none.
    Unmatched,
}

/// When two rows meet.
#[derive(Debug, Clone, PartialEq)]
pub enum On {
    /// `on l.a = r.b`.
    Condition(Expr),
    /// `on a and b`: both have the same values in these fields.
    Same(Vec<String>),
    /// `a, b`, or every field that both have. Of two fields with one name, one is kept: that of the search where
    /// `overwrites` is set.
    Fields {
        names: Vec<String>,
        overwrites: bool,
    },
}

/// `lookup b k as id replace name as title`: each field of the search, and its name beside the rows.
#[derive(Debug, Clone, PartialEq)]
pub struct Lookup {
    pub search: Query,
    pub keys: Vec<(String, String)>,
    /// The fields to add, every one without any.
    pub outputs: Vec<(String, String)>,
    /// Whether a value goes only where the row has none.
    pub fills: bool,
}

/// `rex field=a [mode=extract|sed] '(?<b>\w+)' [max_match=1] [offset_field=c]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Rex {
    pub field: String,
    pub pattern: String,
    pub is_sed: bool,
    /// The most matches that a group lists: up to 1, it gives a text.
    pub most: usize,
    pub offsets: Option<String>,
}

/// What takes the place of missing values.
#[derive(Debug, Clone, PartialEq)]
pub enum Fill {
    /// `with 0`: of every field.
    All(Expr),
    /// `using a = 0, b = c`: of each of these.
    Each(Vec<(String, Expr)>),
}

/// `sma(3, n) as b`: the average of a row and those before it, `wma` with the newer ones counting for more.
#[derive(Debug, Clone, PartialEq)]
pub struct Trend {
    pub is_weighted: bool,
    pub points: usize,
    pub field: String,
    pub name: String,
}

/// `addtotals [row=true] [col=false] [fieldname='Total'] [labelfield='a'] [label='Total'] [a, b]`, and `addcoltotals`,
/// which has only the row of totals.
#[derive(Debug, Clone, PartialEq)]
pub struct Totals {
    /// The column that has the sum of each row.
    pub row: Option<String>,
    /// Whether a last row has the sum of each column.
    pub column: bool,
    /// Where the last row has its label.
    pub label_field: Option<String>,
    pub label: String,
    /// The fields to add up, every number without any.
    pub fields: Vec<String>,
}

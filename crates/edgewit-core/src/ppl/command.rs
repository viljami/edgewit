//! The commands of a PPL query (ADR 0048, ADR 0050, ADR 0408, ADR 0409).
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/index/>

use super::parser::Query;
use crate::sql::{
    expression::Expr,
    parser::{Order, Select},
};

pub mod named;

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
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
    /// `eval a = n + 1, b = upper(k)`: each field and its expression, in order.
    Eval(Vec<(String, Expr)>),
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

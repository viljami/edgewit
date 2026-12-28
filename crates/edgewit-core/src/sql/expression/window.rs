//! Window functions (ADR 0418): a value for each row from the rows that `OVER` puts it with, in their order.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/sql/window-functions/>

use super::{Aggregate, Expr};

/// `function OVER (PARTITION BY partition ORDER BY order)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub function: Over,
    pub partition: Vec<Expr>,
    pub order: Vec<By>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Over {
    /// `ROW_NUMBER()`.
    RowNumber,
    /// `RANK()`: rows that are equal in the order share a number, and the next one counts them all.
    Rank,
    /// `DENSE_RANK()`: as `RANK()`, without a gap after equal rows.
    DenseRank,
    /// Of the rows up to this one and its equals in the order; without an order, of all.
    Aggregate(Aggregate),
}

/// One part of the `ORDER BY` of a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct By {
    pub expr: Expr,
    pub ascending: bool,
    pub nulls_first: bool,
}

impl Over {
    /// The function without an argument that `name` names.
    pub(super) fn ranking(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "row_number" => Self::RowNumber,
            "rank" => Self::Rank,
            "dense_rank" => Self::DenseRank,
            _ => return None,
        })
    }
}

impl Window {
    /// The expressions right under the window. What the aggregate is of is among them, and not the aggregate: it is none of
    /// a group.
    pub(super) fn inner(&self) -> Vec<&Expr> {
        let of = match &self.function {
            Over::Aggregate(aggregate) => aggregate.inner(),
            Over::RowNumber | Over::Rank | Over::DenseRank => Vec::new(),
        };
        let order = self.order.iter().map(|by| &by.expr);
        of.into_iter().chain(&self.partition).chain(order).collect()
    }

    /// The window with what `each` makes of the expressions right under it.
    pub(super) fn with(&self, each: &dyn Fn(&Expr) -> Expr) -> Self {
        Self {
            function: match &self.function {
                Over::Aggregate(aggregate) => Over::Aggregate(aggregate.with(each)),
                other => other.clone(),
            },
            partition: self.partition.iter().map(each).collect(),
            order: self
                .order
                .iter()
                .map(|by| By {
                    expr: each(&by.expr),
                    ..by.clone()
                })
                .collect(),
        }
    }
}

//! Going through the parts of an expression: which fields and aggregates it has, and what to put in their place.

use super::{Aggregate, Case, Expr, Window, full_text::FullText, highlight::Highlight};
use crate::{ppl::subsearch::Subsearch, sql::rows::HIGHLIGHTED};

impl Expr {
    /// The expressions right under this one, in the order written.
    pub(super) fn inner(&self) -> Vec<&Self> {
        match self {
            Self::Field(_)
            | Self::Literal(_)
            | Self::Highlight(_)
            | Self::Select(_)
            | Self::Exists(_) => Vec::new(),
            Self::InSelect(inner, _)
            | Self::Negate(inner)
            | Self::Not(inner)
            | Self::IsNull(inner)
            | Self::Cast(inner, _)
            | Self::Span(inner, _)
            | Self::Lambda(_, inner)
            | Self::Interval(inner, _) => vec![inner],
            Self::Arith(_, left, right)
            | Self::Compare(_, left, right)
            | Self::Join(_, left, right)
            | Self::Like(left, right)
            | Self::Regexp(left, right) => vec![left, right],
            Self::Between(value, low, high) => vec![value, low, high],
            Self::In(value, list) => std::iter::once(&**value).chain(list).collect(),
            Self::Case(case) => {
                let whens = case.whens.iter().flat_map(|(when, then)| [when, then]);
                case.operand
                    .iter()
                    .chain(whens)
                    .chain(&case.otherwise)
                    .collect()
            }
            Self::Call(_, args) => args.iter().collect(),
            Self::Search(search) => search.values().iter().collect(),
            Self::FullText(call) => call.field.iter().collect(),
            Self::Aggregate(aggregate) => aggregate.inner(),
            Self::Window(window) => window.inner(),
        }
    }

    /// How many parts the expression has.
    #[must_use]
    pub fn size(&self) -> usize {
        1 + self.inner().into_iter().map(Self::size).sum::<usize>()
    }

    /// Adds the fields the expression reads to `names`.
    pub fn fields(&self, names: &mut Vec<String>) {
        match self {
            Self::Field(name) => names.push(name.clone()),
            Self::Highlight(_) => names.push(HIGHLIGHTED.to_owned()),
            Self::Lambda(own, inner) => {
                let mut read = Vec::new();
                inner.fields(&mut read);
                names.extend(read.into_iter().filter(|name| !own.contains(name)));
                return;
            }
            _ => {}
        }
        for inner in self.inner() {
            inner.fields(names);
        }
    }

    /// Adds the aggregates of the expression that `found` does not have.
    pub fn aggregates(&self, found: &mut Vec<Aggregate>) {
        if let Self::Aggregate(aggregate) = self {
            if !found.contains(aggregate) {
                found.push((**aggregate).clone());
            }
            return;
        }
        for inner in self.inner() {
            inner.aggregates(found);
        }
    }

    /// Whether the expression computes an aggregate.
    #[must_use]
    pub fn has_aggregate(&self) -> bool {
        matches!(self, Self::Aggregate(_)) || self.inner().into_iter().any(Self::has_aggregate)
    }

    /// Adds the window functions of the expression that `found` does not have.
    pub fn windows(&self, found: &mut Vec<Window>) {
        if let Self::Window(window) = self {
            if !found.contains(window) {
                found.push((**window).clone());
            }
            return;
        }
        for inner in self.inner() {
            inner.windows(found);
        }
    }

    /// Whether the expression has a window function.
    #[must_use]
    pub fn has_window(&self) -> bool {
        matches!(self, Self::Window(_)) || self.inner().into_iter().any(Self::has_window)
    }

    /// Adds the full-text functions of the expression to `found`.
    pub fn full_texts<'a>(&'a self, found: &mut Vec<&'a FullText>) {
        if let Self::FullText(call) = self {
            found.push(call);
        }
        for inner in self.inner() {
            inner.full_texts(found);
        }
    }

    /// Adds what the expression highlights to `found`.
    pub fn highlights<'a>(&'a self, found: &mut Vec<&'a Highlight>) {
        if let Self::Highlight(call) = self {
            found.push(call);
        }
        for inner in self.inner() {
            inner.highlights(found);
        }
    }

    /// Whether the expression searches: it has a full-text function.
    #[must_use]
    pub fn searches(&self) -> bool {
        let mut found = Vec::new();
        self.full_texts(&mut found);
        !found.is_empty()
    }

    /// Adds the parts that are answered by a `SELECT` to `found`, and none that stands in another of them.
    pub fn subqueries<'a>(&'a self, found: &mut Vec<&'a Self>) {
        if matches!(self, Self::Select(_) | Self::InSelect(..) | Self::Exists(_)) {
            found.push(self);
            return;
        }
        for inner in self.inner() {
            inner.subqueries(found);
        }
    }

    /// Adds the searches in brackets of the expression to `found`.
    pub fn subsearches<'a>(&'a self, found: &mut Vec<&'a Subsearch>) {
        if let Self::Search(search) = self {
            found.push(search);
        }
        for inner in self.inner() {
            inner.subsearches(found);
        }
    }

    /// The expression with what `other` gives for a part in the place of that part, from the outside in.
    #[must_use]
    pub fn replaced(&self, other: &dyn Fn(&Self) -> Option<Self>) -> Self {
        if let Some(other) = other(self) {
            return other;
        }
        let each = |inner: &Self| inner.replaced(other);
        let boxed = |inner: &Self| Box::new(each(inner));
        let all = |list: &[Self]| list.iter().map(each).collect();
        match self {
            Self::Field(_)
            | Self::Literal(_)
            | Self::Highlight(_)
            | Self::Select(_)
            | Self::Exists(_) => self.clone(),
            Self::InSelect(inner, select) => Self::InSelect(boxed(inner), select.clone()),
            Self::Negate(inner) => Self::Negate(boxed(inner)),
            Self::Not(inner) => Self::Not(boxed(inner)),
            Self::IsNull(inner) => Self::IsNull(boxed(inner)),
            Self::Cast(inner, name) => Self::Cast(boxed(inner), name.clone()),
            Self::Lambda(own, inner) => {
                let is_own = |part: &Self| matches!(part, Self::Field(name) if own.contains(name));
                let inner = inner.replaced(&|part| other(part).filter(|_| !is_own(part)));
                Self::Lambda(own.clone(), Box::new(inner))
            }
            Self::Span(inner, step) => Self::Span(boxed(inner), step.clone()),
            Self::Interval(inner, unit) => Self::Interval(boxed(inner), *unit),
            Self::Arith(op, left, right) => Self::Arith(*op, boxed(left), boxed(right)),
            Self::Compare(op, left, right) => Self::Compare(*op, boxed(left), boxed(right)),
            Self::Join(join, left, right) => Self::Join(*join, boxed(left), boxed(right)),
            Self::Like(left, right) => Self::Like(boxed(left), boxed(right)),
            Self::Regexp(left, right) => Self::Regexp(boxed(left), boxed(right)),
            Self::Between(value, low, high) => Self::Between(boxed(value), boxed(low), boxed(high)),
            Self::In(value, list) => Self::In(boxed(value), all(list)),
            Self::Case(case) => Self::Case(Box::new(Case {
                operand: case.operand.as_ref().map(each),
                whens: case
                    .whens
                    .iter()
                    .map(|(when, then)| (each(when), each(then)))
                    .collect(),
                otherwise: case.otherwise.as_ref().map(each),
            })),
            Self::Call(name, args) => Self::Call(name.clone(), all(args)),
            Self::Search(search) => Self::Search(Box::new(search.with(&each))),
            Self::FullText(call) => Self::FullText(Box::new(FullText {
                field: call.field.as_ref().map(each),
                ..(**call).clone()
            })),
            Self::Aggregate(aggregate) => Self::Aggregate(Box::new(aggregate.with(&each))),
            Self::Window(window) => Self::Window(Box::new(window.with(&each))),
        }
    }
}

impl Aggregate {
    /// The expressions right under it.
    pub(super) fn inner(&self) -> Vec<&Expr> {
        let parts = [&self.argument, &self.filter, &self.time];
        parts.into_iter().flatten().collect()
    }

    /// The aggregate with what `each` makes of the expressions right under it.
    pub(super) fn with(&self, each: &dyn Fn(&Expr) -> Expr) -> Self {
        Self {
            argument: self.argument.as_ref().map(each),
            filter: self.filter.as_ref().map(each),
            time: self.time.as_ref().map(each),
            ..self.clone()
        }
    }
}

impl Window {
    /// Whether one of its expressions has a window function itself.
    #[must_use]
    pub fn holds_window(&self) -> bool {
        self.inner().into_iter().any(Expr::has_window)
    }
}

#[cfg(test)]
mod tests;

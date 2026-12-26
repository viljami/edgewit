//! Expressions such as `ln(title) * 2 + (fresh > 3 ? 1 : 0)`, in the language of Lucene's expressions, whose names are those
//! of features and parameters.
//! <https://docs.opensearch.org/3.10/search-plugins/ltr/advanced-functionality/>

use num_traits::AsPrimitive;

use crate::Refusal;
use functions::Function;
use parse::Parser;

mod functions;
mod parse;

/// A parsed expression.
#[derive(Debug, Clone, PartialEq)]
pub struct Expression {
    root: Part,
    names: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
enum Part {
    Number(f64),
    /// A number written as `0x1F` or `017`.
    Whole(i64),
    /// The place of a name in [`Expression::names`].
    Name(usize),
    Negative(Box<Part>),
    Not(Box<Part>),
    BitNot(Box<Part>),
    Two(Operator, Box<(Part, Part)>),
    Choice(Box<(Part, Part, Part)>),
    Call(Function, Vec<Part>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operator {
    Times,
    Over,
    Rest,
    Plus,
    Minus,
    Left,
    Right,
    RightUnsigned,
    Less,
    LessOrEqual,
    More,
    MoreOrEqual,
    Equal,
    Unequal,
    BitAnd,
    BitXor,
    BitOr,
    And,
    Or,
}

impl Expression {
    /// Reads `text`.
    ///
    /// # Errors
    ///
    /// It is not an expression, or calls a function that there is not.
    pub fn parse(text: &str) -> Result<Self, Refusal> {
        let (root, names) = Parser::new(text).all().map_err(|why| {
            let why = Refusal::new(
                "parse_exception",
                format!("Invalid expression '{text}': {why}"),
            );
            why.within("script_exception", "compile error")
        })?;
        Ok(Self { root, names })
    }

    /// The names in it, each once.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// What it is when `value` gives what the name at a place of [`Expression::names`] stands for.
    pub fn value(&self, value: impl Fn(usize) -> f64) -> f64 {
        self.root.value(&value)
    }
}

impl Part {
    fn value(&self, names: &impl Fn(usize) -> f64) -> f64 {
        let flag = |is_true: bool| if is_true { 1.0 } else { 0.0 };
        match self {
            Self::Number(number) => *number,
            Self::Name(place) => names(*place),
            Self::Negative(part) => -part.value(names),
            Self::Not(part) => flag(!part.is_true(names)),
            Self::Choice(parts) => {
                let (condition, yes, no) = &**parts;
                if condition.is_true(names) { yes } else { no }.value(names)
            }
            Self::Call(function, parts) => {
                let values: Vec<f64> = parts.iter().map(|part| part.value(names)).collect();
                function.value(&values)
            }
            Self::Two(operator, parts) => {
                let (left, right) = (&parts.0, &parts.1);
                let values = || (left.value(names), right.value(names));
                match operator {
                    Operator::And => flag(left.is_true(names) && right.is_true(names)),
                    Operator::Or => flag(left.is_true(names) || right.is_true(names)),
                    Operator::Less => flag(values().0 < values().1),
                    Operator::LessOrEqual => flag(values().0 <= values().1),
                    Operator::More => flag(values().0 > values().1),
                    Operator::MoreOrEqual => flag(values().0 >= values().1),
                    Operator::Equal => {
                        flag(values().0.partial_cmp(&values().1) == Some(std::cmp::Ordering::Equal))
                    }
                    Operator::Unequal => {
                        flag(values().0.partial_cmp(&values().1) != Some(std::cmp::Ordering::Equal))
                    }
                    Operator::Times => values().0 * values().1,
                    Operator::Over => values().0 / values().1,
                    Operator::Rest => values().0 % values().1,
                    Operator::Plus => values().0 + values().1,
                    Operator::Minus => values().0 - values().1,
                    _ => self.whole(names).as_(),
                }
            }
            Self::Whole(_) | Self::BitNot(_) => self.whole(names).as_(),
        }
    }

    /// The value as a whole number, which operators on bits work with.
    fn whole(&self, names: &impl Fn(usize) -> f64) -> i64 {
        match self {
            Self::Whole(number) => *number,
            Self::BitNot(part) => !part.whole(names),
            Self::Two(operator, parts) => {
                let (left, right) = (&parts.0, &parts.1);
                let by = || AsPrimitive::<u32>::as_(right.short(names) & 63);
                match operator {
                    Operator::BitAnd => left.whole(names) & right.whole(names),
                    Operator::BitXor => left.whole(names) ^ right.whole(names),
                    Operator::BitOr => left.whole(names) | right.whole(names),
                    Operator::Left => left.whole(names) << by(),
                    Operator::Right => left.whole(names) >> by(),
                    Operator::RightUnsigned => {
                        (left.whole(names).cast_unsigned() >> by()).cast_signed()
                    }
                    _ => self.value(names).as_(),
                }
            }
            _ => self.value(names).as_(),
        }
    }

    /// The value as an `int` of Java: that of a whole number loses its upper bits, another one stops at the ends.
    fn short(&self, names: &impl Fn(usize) -> f64) -> i32 {
        let is_whole = match self {
            Self::Whole(_) | Self::BitNot(_) => true,
            Self::Two(operator, _) => matches!(
                operator,
                Operator::BitAnd
                    | Operator::BitXor
                    | Operator::BitOr
                    | Operator::Left
                    | Operator::Right
                    | Operator::RightUnsigned
            ),
            _ => false,
        };
        if is_whole {
            self.whole(names).as_()
        } else {
            self.value(names).as_()
        }
    }

    /// Whether a condition holds: `0.5` is `0` for it.
    fn is_true(&self, names: &impl Fn(usize) -> f64) -> bool {
        self.short(names) != 0
    }
}

#[cfg(test)]
mod tests;

//! How Lucene shows what an `intervals` query looks for.

use std::fmt;

use super::source::{Alike, Side, Source};
use crate::search::term_pattern::Kind;

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |all: &[Self]| -> Vec<String> { all.iter().map(Self::to_string).collect() };
        match self {
            Self::Nothing => f.write_str("no_match"),
            Self::Word(word) => f.write_str(word),
            Self::Words { like, .. } => write!(f, "MultiTerm({like})"),
            Self::Block(all) => write!(f, "BLOCK({})", list(all).join(",")),
            Self::Ordered(all) => write!(f, "ORDERED({})", list(all).join(",")),
            Self::Unordered(all) => write!(f, "UNORDERED({})", list(all).join(",")),
            Self::Any(all) => {
                let mut all = list(all);
                all.sort_unstable();
                write!(f, "or({})", all.join(","))
            }
            Self::Repeat {
                source,
                times,
                name,
            } => {
                let all = vec![source.to_string(); *times].join(",");
                match name {
                    Some(name) => write!(f, "{name}({all})"),
                    None => f.write_str(&all),
                }
            }
            Self::MaxGaps(most, source) => write!(f, "MAXGAPS/{most}({source})"),
            Self::Extended(source, before, after) => write!(f, "EXTEND({source},{before},{after})"),
            Self::Beside(source, Side::Before) => write!(f, "PRECEDING({source})"),
            Self::Beside(source, Side::After) => write!(f, "FOLLOWING({source})"),
            Self::Related(relation, of, to) => write!(f, "{}({of},{to})", relation.shown()),
            Self::Fixed(field, source) => write!(f, "FIELD({field},{source})"),
            Self::Chosen(choice, source) => write!(f, "FILTER({})({source})", choice.name()),
        }
    }
}

impl fmt::Display for Alike {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pattern {
                kind: Kind::Prefix,
                value,
                ..
            } => write!(f, "{value}*"),
            Self::Pattern { value, .. } => f.write_str(value),
            Self::Near { given, .. } => f.write_str(given),
        }
    }
}

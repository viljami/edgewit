//! A tree of spans: what words, phrases and the rules over them are made of, for a score as for marking them in a text.

use super::found::{Found, Marks, Of, any, containing, first, ordered, unordered, within, without};

/// A span of words, which a `W` stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part<W> {
    Word(W),
    /// These, one after the other or in any order, with at most `slop` words between them.
    Near {
        parts: Vec<Self>,
        slop: i32,
        in_order: bool,
    },
    Any(Vec<Self>),
    /// So many words, whatever they are, or none.
    Gap(i32),
    /// The first where the second is not, nor within so many words before and after.
    Not(Box<[Self; 2]>, i32, i32),
    /// One that is over at a position.
    First(Box<Self>, i32),
    /// The first around the second.
    Containing(Box<[Self; 2]>),
    /// The second within the first.
    Within(Box<[Self; 2]>),
    /// One that goes by the name of this field.
    As(String, Box<Self>),
}

impl<W> Part<W> {
    /// These one right after the other.
    #[must_use]
    pub fn phrase(parts: Vec<Self>) -> Self {
        Self::Near {
            parts,
            slop: 0,
            in_order: true,
        }
    }

    /// The parts it is made of.
    fn inner(&self) -> &[Self] {
        match self {
            Self::Word(_) | Self::Gap(_) => &[],
            Self::Near { parts, .. } | Self::Any(parts) => parts,
            Self::Not(parts, ..) | Self::Containing(parts) | Self::Within(parts) => &parts[..],
            Self::First(part, _) | Self::As(_, part) => std::slice::from_ref(part),
        }
    }

    /// The words that it is found by, so without those that it must not be near to.
    #[must_use]
    pub fn words(&self) -> Vec<&W> {
        match self {
            Self::Word(word) => vec![word],
            Self::Not(parts, ..) => parts[0].words(),
            part => part.inner().iter().flat_map(Self::words).collect(),
        }
    }

    /// Whether a part of it goes by the name of another field.
    #[must_use]
    pub fn is_masked(&self) -> bool {
        matches!(self, Self::As(..)) || self.inner().iter().any(Self::is_masked)
    }

    /// The same tree with what `with` makes of each word.
    ///
    /// # Errors
    ///
    /// Those of `with`.
    pub fn map<V, E>(&self, with: &mut dyn FnMut(&W) -> Result<V, E>) -> Result<Part<V>, E> {
        let mut all = |parts: &[Self]| -> Result<Vec<Part<V>>, E> {
            parts.iter().map(|part| part.map(with)).collect()
        };
        Ok(match self {
            Self::Word(word) => Part::Word(with(word)?),
            Self::Near {
                parts,
                slop,
                in_order,
            } => Part::Near {
                parts: all(parts)?,
                slop: *slop,
                in_order: *in_order,
            },
            Self::Any(parts) => Part::Any(all(parts)?),
            Self::Gap(size) => Part::Gap(*size),
            Self::Not(parts, pre, post) => Part::Not(two(parts, with)?, *pre, *post),
            Self::First(part, end) => Part::First(Box::new(part.map(with)?), *end),
            Self::Containing(parts) => Part::Containing(two(parts, with)?),
            Self::Within(parts) => Part::Within(two(parts, with)?),
            Self::As(field, part) => Part::As(field.clone(), Box::new(part.map(with)?)),
        })
    }

    /// Where it is, when each of its words is where `places` says.
    pub fn found<M: Marks>(
        &mut self,
        places: &mut dyn FnMut(&mut W) -> Vec<Found<M>>,
    ) -> Vec<Found<M>> {
        match self {
            Self::Word(word) => places(word),
            Self::Any(parts) => any(parts.iter_mut().map(|part| part.found(places)).collect()),
            Self::Near {
                parts,
                slop,
                in_order: true,
            } => {
                let parts = parts.iter_mut().map(|part| match part {
                    Self::Gap(width) => Of::Gap(*width),
                    part => Of::Found(part.found(places)),
                });
                ordered(&parts.collect::<Vec<_>>(), *slop)
            }
            Self::Near { parts, slop, .. } => {
                let parts = parts.iter_mut().map(|part| part.found(places));
                unordered(&parts.collect::<Vec<_>>(), *slop)
            }
            Self::Not(parts, pre, post) => {
                let [spans, others] = &mut **parts;
                without(spans.found(places), &others.found(places), (*pre, *post))
            }
            Self::First(part, end) => first(part.found(places), *end),
            Self::Containing(parts) => {
                let [big, little] = &mut **parts;
                containing(big.found(places), &little.found(places))
            }
            Self::Within(parts) => {
                let [big, little] = &mut **parts;
                within(little.found(places), &big.found(places))
            }
            Self::As(_, part) => part.found(places),
            Self::Gap(_) => Vec::new(),
        }
    }
}

type Two<V> = Box<[Part<V>; 2]>;

fn two<W, V, E>(
    parts: &[Part<W>; 2],
    with: &mut dyn FnMut(&W) -> Result<V, E>,
) -> Result<Two<V>, E> {
    Ok(Box::new([parts[0].map(with)?, parts[1].map(with)?]))
}

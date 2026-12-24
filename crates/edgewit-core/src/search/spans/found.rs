//! Where spans are in one document, and how they combine, step by step as Lucene's `Spans` do it: which places count when
//! some overlap follows from the order in which its iterators move on.

use crate::{search::heap::Heap, stop::Pace};

/// What a span is found with: nothing for a score, the words themselves to mark them.
pub trait Marks: Clone + Default {
    fn add(&mut self, other: &Self);
}

impl Marks for () {
    fn add(&mut self, (): &Self) {}
}

impl Marks for Vec<usize> {
    fn add(&mut self, other: &Self) {
        self.extend(other);
    }
}

/// Where a span is: from the position of its first word to the one after its last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found<M> {
    pub start: i32,
    pub end: i32,
    /// How far apart its parts are: the wider, the less it counts.
    pub width: i32,
    pub marks: M,
}

impl<M> Found<M> {
    /// The word at `position`.
    pub fn word(position: u32, marks: M) -> Self {
        let start = i32::try_from(position).unwrap_or(i32::MAX - 1);
        Self {
            start,
            end: start + 1,
            width: 0,
            marks,
        }
    }
}

/// A part of a phrase: where it is, by start and then by end, or a gap of so many words.
pub enum Of<M> {
    Found(Vec<Found<M>>),
    Gap(i32),
}

/// Where one of `parts` is.
#[must_use]
pub fn any<M: Marks>(parts: Vec<Vec<Found<M>>>) -> Vec<Found<M>> {
    let mut found: Vec<Found<M>> = parts.into_iter().flatten().collect();
    found.sort_by_key(|found| (found.start, found.end));
    found
}

/// Goes from place to place of a part. It starts before the first one, at `-1`.
enum Walk<'a, M> {
    Found {
        places: &'a [Found<M>],
        /// One more than the place it is at.
        next: usize,
    },
    /// A gap is wherever it is asked to be.
    Gap { at: i32, width: i32 },
}

impl<'a, M: Marks> Walk<'a, M> {
    fn new(part: &'a Of<M>) -> Self {
        match part {
            Of::Found(places) => Self::Found { places, next: 0 },
            Of::Gap(width) => Self::Gap {
                at: -1,
                width: *width,
            },
        }
    }

    fn place(&self) -> Option<&'a Found<M>> {
        match self {
            Self::Found { places, next } => next.checked_sub(1).and_then(|at| places.get(at)),
            Self::Gap { .. } => None,
        }
    }

    /// Goes to the next place, if there is one.
    fn step(&mut self) -> bool {
        match self {
            Self::Found { places, next } => {
                *next += 1;
                *next <= places.len()
            }
            Self::Gap { at, .. } => {
                *at = at.saturating_add(1);
                true
            }
        }
    }

    /// Goes to the first place at or after `position`, if there is one. It never goes back.
    fn reach(&mut self, position: i32) -> bool {
        if let Self::Gap { at, .. } = self {
            *at = position;
            return true;
        }
        while self.start() < position {
            if !self.step() {
                return false;
            }
        }
        true
    }

    fn start(&self) -> i32 {
        match self {
            Self::Gap { at, .. } => *at,
            Self::Found { .. } => self.place().map_or(-1, |place| place.start),
        }
    }

    fn end(&self) -> i32 {
        match self {
            Self::Gap { at, width } => at.saturating_add(*width),
            Self::Found { .. } => self.place().map_or(-1, |place| place.end),
        }
    }

    fn mark(&self, marks: &mut M) {
        if let Some(place) = self.place() {
            marks.add(&place.marks);
        }
    }
}

/// Where `parts` follow each other with at most `slop` words between them: from each place of the first part, each next
/// one moves on to its nearest place.
#[must_use]
pub fn ordered<M: Marks>(parts: &[Of<M>], slop: i32) -> Vec<Found<M>> {
    let mut all = Vec::new();
    // Gaps alone are nowhere.
    if parts.iter().all(|part| matches!(part, Of::Gap(_))) {
        return all;
    }
    let mut walks: Vec<Walk<'_, M>> = parts.iter().map(Walk::new).collect();
    let Some((first, rest)) = walks.split_first_mut() else {
        return all;
    };
    let mut pace = Pace::default();
    while !pace.late() && first.step() {
        let (start, mut end) = (first.start(), first.end());
        let mut width = 0_i32;
        let mut marks = M::default();
        first.mark(&mut marks);
        for part in &mut *rest {
            if !part.reach(end) {
                return all;
            }
            width = width.saturating_add(part.start().saturating_sub(end));
            end = part.end();
            part.mark(&mut marks);
        }
        if width <= slop {
            all.push(Found {
                start,
                end,
                width,
                marks,
            });
        }
    }
    all
}

/// Where `parts` are in any order, also over each other, with at most `slop` words more than they have themselves. The
/// one that starts first moves on, until it has no more places.
#[must_use]
pub fn unordered<M: Marks>(parts: &[Vec<Found<M>>], slop: i32) -> Vec<Found<M>> {
    let mut all = Vec::new();
    let mut walks: Vec<_> = parts.iter().map(|part| part.iter()).collect();
    let mut at: Vec<&Found<M>> = walks.iter_mut().filter_map(Iterator::next).collect();
    if at.len() < parts.len() {
        return all;
    }
    // Which of two places that are the same moves on first decides what is found.
    let mut queue = Heap::default();
    for (part, place) in at.iter().enumerate() {
        queue.add((place.start, place.end), part);
    }
    // Lucene keeps the last end that it has seen, also once no part is there any more.
    let mut last = at.iter().map(|place| place.end).max().unwrap_or(-1);
    let mut pace = Pace::default();
    while let Some(&((start, _), part)) = queue.first()
        && !pace.late()
    {
        let own: i32 = at.iter().map(|place| place.end - place.start).sum();
        let width = last - start;
        if width - own <= slop {
            let mut marks = M::default();
            for place in &at {
                marks.add(&place.marks);
            }
            all.push(Found {
                start,
                end: last,
                width,
                marks,
            });
        }
        let Some(next) = walks[part].next() else {
            break;
        };
        at[part] = next;
        last = last.max(next.end);
        queue.replace_first(((next.start, next.end), part));
    }
    all
}

/// The places of `spans` with none of `others` in them, nor within `pre` words before and `post` after.
#[must_use]
pub fn without<M: Marks>(
    mut spans: Vec<Found<M>>,
    others: &[Found<M>],
    (pre, post): (i32, i32),
) -> Vec<Found<M>> {
    let mut at = 0;
    spans.retain(|span| {
        while others
            .get(at)
            .is_some_and(|other| other.end <= span.start.saturating_sub(pre))
        {
            at += 1;
        }
        others
            .get(at)
            .is_none_or(|other| other.start.saturating_sub(post) >= span.end)
    });
    spans
}

/// The places of `spans` that are over at `end`.
#[must_use]
pub fn first<M: Marks>(mut spans: Vec<Found<M>>, end: i32) -> Vec<Found<M>> {
    spans.retain(|span| span.end <= end);
    spans
}

/// The places of `big` around one of `little`.
#[must_use]
pub fn containing<M: Marks>(big: Vec<Found<M>>, little: &[Found<M>]) -> Vec<Found<M>> {
    let (mut all, mut at) = (Vec::new(), 0);
    for mut span in big {
        while little.get(at).is_some_and(|inner| inner.start < span.start) {
            at += 1;
        }
        let Some(inner) = little.get(at) else {
            break;
        };
        if span.end >= inner.end {
            span.marks.add(&inner.marks);
            all.push(span);
        }
    }
    all
}

/// The places of `little` within one of `big`.
#[must_use]
pub fn within<M: Marks>(little: Vec<Found<M>>, big: &[Found<M>]) -> Vec<Found<M>> {
    let (mut all, mut at) = (Vec::new(), 0);
    for mut span in little {
        while big.get(at).is_some_and(|outer| outer.end < span.end) {
            at += 1;
        }
        let Some(outer) = big.get(at) else {
            break;
        };
        if outer.start <= span.start {
            span.marks.add(&outer.marks);
            all.push(span);
        }
    }
    all
}

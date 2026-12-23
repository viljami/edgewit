//! Lucene's `SloppyPhraseMatcher` (ADR 0011): how often a phrase occurs in a document with its terms at most `slop`
//! moves from their places, each occurrence weighted `1 / (1 + its length)`. The order in which Lucene finds
//! occurrences decides which ones it counts, so this follows its algorithm step by step, repeated terms included.

/// One query term's positions in the document, as Lucene's `PhrasePositions`.
struct Term<'a> {
    positions: &'a [u32],
    /// How many of `positions` have been read.
    read: usize,
    /// The current position minus `offset`: where the phrase would start.
    position: i64,
    /// The term's position in the query.
    offset: i64,
    /// The terms of the query that are the same term as this one, by offset, and this term's place among them.
    group: Option<(usize, usize)>,
}

impl Term<'_> {
    fn next_position(&mut self) -> bool {
        let Some(&position) = self.positions.get(self.read) else {
            return false;
        };
        self.read += 1;
        self.position = i64::from(position) - self.offset;
        true
    }

    /// The position in the document: Lucene's `tpPos`.
    fn document_position(&self) -> i64 {
        self.position + self.offset
    }
}

struct Matcher<'a> {
    terms: Vec<Term<'a>>,
    /// Terms in Lucene's priority queue.
    queued: Vec<bool>,
    /// For each repeated term, the indices of its occurrences in the query, by offset.
    groups: Vec<Vec<usize>>,
    /// The largest position of any term.
    end: i64,
    slop: i64,
    match_length: i64,
    positioned: bool,
}

/// The sloppy frequency of a phrase in one document. `terms` holds each query term's document positions (sorted),
/// its position in the query and an id that is the same for the same term. With `several`, a term may stand for
/// several, so that those with the same id need not have the same positions.
#[must_use]
pub fn freq(terms: &[(&[u32], u32, usize)], slop: u32, several: bool) -> f32 {
    let mut matcher = Matcher::new(terms, slop, several);
    let mut freq = 0.0_f32;
    while matcher.next_match() {
        freq += 1.0 / (1.0 + i64_f32(matcher.match_length));
    }
    freq
}

impl<'a> Matcher<'a> {
    fn new(terms: &[(&'a [u32], u32, usize)], slop: u32, several: bool) -> Self {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut group_of: Vec<(usize, usize)> = Vec::new();
        for (index, (_, _, id)) in terms.iter().enumerate() {
            if terms.iter().filter(|(_, _, other)| other == id).count() < 2 {
                continue;
            }
            if let Some(&(_, group)) = group_of.iter().find(|(other, _)| other == id) {
                groups[group].push(index);
            } else {
                group_of.push((*id, groups.len()));
                groups.push(vec![index]);
            }
        }
        for group in &mut groups {
            group.sort_by_key(|&index| terms[index].1);
        }
        let mut matcher = Self {
            terms: terms
                .iter()
                .map(|&(positions, offset, _)| Term {
                    positions,
                    read: 0,
                    position: 0,
                    offset: i64::from(offset),
                    group: None,
                })
                .collect(),
            queued: vec![false; terms.len()],
            groups,
            end: i64::MIN,
            slop: i64::from(slop),
            match_length: i64::MAX,
            positioned: false,
        };
        for (group, members) in matcher.groups.iter().enumerate() {
            for (place, &index) in members.iter().enumerate() {
                matcher.terms[index].group = Some((group, place));
            }
        }
        matcher.positioned = matcher.init(several);
        matcher
    }

    /// Lucene's `initPhrasePositions`: every term at its first position, the later occurrences of a repeated term
    /// moved on so that they start apart, then all queued.
    fn init(&mut self, several: bool) -> bool {
        for term in &mut self.terms {
            if !term.next_position() {
                return false;
            }
        }
        if several && !self.part_groups() {
            return false;
        }
        for members in self.groups.iter().filter(|_| !several) {
            for (place, &index) in members.iter().enumerate().skip(1) {
                for _ in 0..place {
                    if !self.terms[index].next_position() {
                        return false;
                    }
                }
            }
        }
        for (index, term) in self.terms.iter().enumerate() {
            self.end = self.end.max(term.position);
            self.queued[index] = true;
        }
        true
    }

    /// The queued term Lucene's `PhraseQueue` puts first: lowest position, then lowest offset.
    fn top(&self) -> usize {
        (0..self.terms.len())
            .filter(|&index| self.queued[index])
            .min_by_key(|&index| (self.terms[index].position, self.terms[index].offset))
            .unwrap_or(0)
    }

    fn pop(&mut self) -> usize {
        let top = self.top();
        self.queued[top] = false;
        top
    }

    fn advance(&mut self, index: usize) -> bool {
        if !self.terms[index].next_position() {
            return false;
        }
        self.end = self.end.max(self.terms[index].position);
        true
    }

    /// The other term of `group` at the document position of `index`.
    fn collision(&self, group: usize, index: usize) -> Option<usize> {
        let at = self.terms[index].document_position();
        self.groups[group]
            .iter()
            .copied()
            .find(|&other| other != index && self.terms[other].document_position() == at)
    }

    fn lesser(&self, index: usize, other: usize) -> usize {
        let (a, b) = (&self.terms[index], &self.terms[other]);
        if (b.position, b.offset) < (a.position, a.offset) {
            other
        } else {
            index
        }
    }

    /// Lucene's `advanceRepeatGroups` for terms that stand for several: moves those of a group on until no two are at
    /// the same document position.
    fn part_groups(&mut self) -> bool {
        for group in 0..self.groups.len() {
            for place in 0..self.groups[group].len() {
                let index = self.groups[group][place];
                while let Some(other) = self.collision(group, index) {
                    let lesser = self.lesser(index, other);
                    if !self.advance(lesser) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Lucene's `advanceRpts`: while another occurrence of the same term sits at the same document position, move
    /// the lesser of the two on.
    fn advance_repeats(&mut self, mut index: usize) -> bool {
        let Some((group, _)) = self.terms[index].group else {
            return true;
        };
        loop {
            let Some(other) = self.collision(group, index) else {
                return true;
            };
            index = self.lesser(index, other);
            if !self.advance(index) {
                return false;
            }
        }
    }

    /// Lucene's `nextMatch`: the next occurrence, shortened as far as moving its first term allows.
    fn next_match(&mut self) -> bool {
        if !self.positioned {
            return false;
        }
        let mut lead = self.pop();
        self.match_length = self.end - self.terms[lead].position;
        let mut next = self.terms[self.top()].position;
        while self.advance(lead) {
            if !self.groups.is_empty() && !self.advance_repeats(lead) {
                break;
            }
            if self.terms[lead].position > next {
                self.queued[lead] = true;
                if self.match_length <= self.slop {
                    return true;
                }
                lead = self.pop();
                next = self.terms[self.top()].position;
                self.match_length = self.end - self.terms[lead].position;
            } else {
                self.match_length = self.match_length.min(self.end - self.terms[lead].position);
            }
        }
        self.positioned = false;
        self.match_length <= self.slop
    }
}

/// A match length as `f32`, rounded as Java's `(float)` cast.
fn i64_f32(value: i64) -> f32 {
    i32::try_from(value).map_or(f32::MAX, |value| super::bm25::f32_of(f64::from(value)))
}

#[cfg(test)]
mod tests;

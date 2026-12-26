//! Numbers sorted into groups by counting them, not by comparing them.

/// Numbers by the group that each is in.
#[derive(Debug)]
pub struct Grouped {
    /// Where the numbers of each group start, and where the last ones end.
    starts: Vec<usize>,
    all: Vec<u32>,
}

impl Grouped {
    /// Those of `pairs`, which gives the group of each first, in `groups` groups. The numbers of a group stay in their order.
    /// It is read twice, first to count.
    pub fn new<I: Iterator<Item = (u32, u32)>>(groups: usize, pairs: impl Fn() -> I) -> Self {
        // Each group counts two places on, where its numbers start while they are filled in.
        let mut starts = vec![0; groups + 2];
        let mut len = 0;
        pairs().for_each(|(group, _)| {
            starts[group as usize + 2] += 1;
            len += 1;
        });
        for group in 2..starts.len() {
            starts[group] += starts[group - 1];
        }
        let mut all = vec![0; len];
        pairs().for_each(|(group, number)| {
            let at = &mut starts[group as usize + 1];
            all[*at] = number;
            *at += 1;
        });
        starts.pop();
        Self { starts, all }
    }

    /// All `numbers` in one group.
    pub fn one(numbers: impl Iterator<Item = u32>) -> Self {
        let all: Vec<u32> = numbers.collect();
        Self {
            starts: vec![0, all.len()],
            all,
        }
    }

    /// Leaves each number once in its group.
    pub fn once(&mut self) {
        let mut kept = 0;
        for group in 1..self.starts.len() {
            let numbers = std::mem::replace(&mut self.starts[group - 1], kept)..self.starts[group];
            self.all[numbers.clone()].sort_unstable();
            for at in numbers {
                if kept == self.starts[group - 1] || self.all[kept - 1] != self.all[at] {
                    self.all[kept] = self.all[at];
                    kept += 1;
                }
            }
        }
        if let Some(end) = self.starts.last_mut() {
            *end = kept;
        }
    }

    #[must_use]
    pub fn of(&self, group: u32) -> &[u32] {
        let group = group as usize;
        match self.starts.get(group..group + 2) {
            Some(&[start, end]) => &self.all[start..end],
            _ => &[],
        }
    }
}

#[cfg(test)]
mod tests;

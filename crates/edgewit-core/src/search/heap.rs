//! Lucene's `PriorityQueue` step by step, for where the order of equal entries decides what is answered.

/// Entries with a key; the one with the smallest key is first.
#[derive(Debug)]
pub struct Heap<K, V>(Vec<(K, V)>);

impl<K, V> Default for Heap<K, V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialOrd, V> Heap<K, V> {
    fn before(&self, a: usize, b: usize) -> bool {
        self.0[a].0 < self.0[b].0
    }

    #[must_use]
    pub fn first(&self) -> Option<&(K, V)> {
        self.0.first()
    }

    #[must_use]
    pub fn entries(&self) -> &[(K, V)] {
        &self.0
    }

    pub fn add(&mut self, key: K, value: V) {
        let mut at = self.0.len();
        self.0.push((key, value));
        while at > 0 && self.before(at, (at - 1) / 2) {
            self.0.swap(at, (at - 1) / 2);
            at = (at - 1) / 2;
        }
    }

    /// Takes the first entry out.
    pub fn pop(&mut self) -> Option<(K, V)> {
        let last = self.0.pop()?;
        if self.0.is_empty() {
            return Some(last);
        }
        let first = std::mem::replace(&mut self.0[0], last);
        self.sift_down();
        Some(first)
    }

    /// Puts `entry` in the place of the first one.
    pub fn replace_first(&mut self, entry: (K, V)) {
        let Some(first) = self.0.first_mut() else {
            return;
        };
        *first = entry;
        self.sift_down();
    }

    fn sift_down(&mut self) {
        let mut at = 0;
        loop {
            let (left, right) = (2 * at + 1, 2 * at + 2);
            let next = if right < self.0.len() && self.before(right, left) {
                right
            } else {
                left
            };
            if next >= self.0.len() || !self.before(next, at) {
                return;
            }
            self.0.swap(at, next);
            at = next;
        }
    }
}

#[cfg(test)]
mod tests;

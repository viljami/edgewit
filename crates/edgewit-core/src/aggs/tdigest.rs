//! A port of t-digest 3.3's `MergingDigest` with the `K_2` scale function and weight limit, the sketch OpenSearch's
//! `percentiles` uses (`TDigestState`, compression 100). Ported step for step, so the centroids and the
//! interpolated quantiles come out bit for bit as OpenSearch's.
//! <https://github.com/tdunning/t-digest/blob/t-digest-3.3/core/src/main/java/com/tdunning/math/stats/MergingDigest.java>

use std::cmp::Ordering;

use crate::breaker;

/// OpenSearch's default `compression` for `percentiles`.
pub const COMPRESSION: f64 = 100.0;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Digest {
    public_compression: f64,
    compression: f64,
    merge_count: usize,
    total_weight: f64,
    mean: Vec<f64>,
    weight: Vec<f64>,
    temp: Vec<(f64, f64)>,
    buffer_size: usize,
    unmerged_weight: f64,
    min: f64,
    max: f64,
}

impl Digest {
    /// An empty digest, sized as `new MergingDigest(compression)` is.
    #[must_use]
    pub fn new(compression: f64) -> Self {
        let compression = compression.max(10.0);
        let spare = if compression < 30.0 { 30.0 } else { 10.0 };
        let size = (2.0 * compression + spare).floor();
        let buffer = 5.0 * size;
        // `bufferSize / size` is an integer division in the original.
        let scale = ((buffer / size).floor() - 1.0).max(1.0);
        Self {
            public_compression: compression,
            compression: scale.sqrt() * compression,
            merge_count: 0,
            total_weight: 0.0,
            mean: Vec::new(),
            weight: Vec::new(),
            temp: Vec::new(),
            buffer_size: whole(buffer),
            unmerged_weight: 0.0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
        }
    }

    /// About how many bytes it keeps.
    #[must_use]
    pub fn kept_bytes(&self) -> usize {
        size_of::<Self>()
            + self.temp.capacity() * size_of::<(f64, f64)>()
            + (self.mean.capacity() + self.weight.capacity()) * size_of::<f64>()
    }

    /// Adds `x` with weight `w`.
    pub fn add(&mut self, x: f64, w: f64) {
        if self.temp.len() + self.mean.len() + 1 >= self.buffer_size {
            let before = self.mean.capacity();
            self.merge_new_values(false, self.compression);
            let grown = self.mean.capacity().saturating_sub(before);
            breaker::grew(grown * 2 * size_of::<f64>());
        }
        let before = self.temp.capacity();
        self.temp.push((x, w));
        let grown = self.temp.capacity().saturating_sub(before);
        breaker::grew(grown * size_of::<(f64, f64)>());
        self.unmerged_weight += w;
        self.min = self.min.min(x);
        self.max = self.max.max(x);
    }

    /// The centroids after compressing with the public compression, as `centroids()` gives them.
    pub fn centroids(&mut self) -> Vec<(f64, f64)> {
        self.merge_new_values(true, self.public_compression);
        self.mean
            .iter()
            .copied()
            .zip(self.weight.iter().copied())
            .collect()
    }

    /// The sum of the weights added.
    #[must_use]
    pub fn size(&self) -> f64 {
        self.total_weight + self.unmerged_weight
    }

    fn merge_new_values(&mut self, force: bool, compression: f64) {
        if self.total_weight == 0.0 && self.unmerged_weight == 0.0 {
            return;
        }
        if force || self.unmerged_weight > 0.0 {
            let incoming = std::mem::take(&mut self.temp);
            let backwards = self.merge_count % 2 == 1;
            self.merge(incoming, self.unmerged_weight, backwards, compression);
            self.merge_count += 1;
            self.unmerged_weight = 0.0;
        }
    }

    fn merge(
        &mut self,
        mut incoming: Vec<(f64, f64)>,
        unmerged: f64,
        backwards: bool,
        compression: f64,
    ) {
        incoming.extend(self.mean.iter().copied().zip(self.weight.iter().copied()));
        let mut order: Vec<usize> = (0..incoming.len()).collect();
        // A stable sort by mean, as `Sort.stableSort`.
        order.sort_by(|a, b| {
            incoming[*a]
                .0
                .partial_cmp(&incoming[*b].0)
                .unwrap_or(Ordering::Equal)
        });
        self.total_weight += unmerged;
        if backwards {
            order.reverse();
        }
        let total = self.total_weight;
        let normalizer = compression / (4.0 * (total / compression).ln() + 24.0);
        let limit = |q: f64| q * (1.0 - q) / normalizer;
        let (first_mean, first_weight) = incoming[order[0]];
        let mut mean = vec![first_mean];
        let mut weight = vec![first_weight];
        let mut so_far = 0.0;
        let count = order.len();
        for (i, &ix) in order.iter().enumerate().skip(1) {
            let (x, w) = incoming[ix];
            let last = weight.len() - 1;
            let proposed = weight[last] + w;
            let q0 = so_far / total;
            let q2 = (so_far + proposed) / total;
            let fits = proposed <= total * limit(q0).min(limit(q2));
            if fits && i != 1 && i != count - 1 {
                weight[last] += w;
                mean[last] += (x - mean[last]) * w / weight[last];
            } else {
                so_far += weight[last];
                mean.push(x);
                weight.push(w);
            }
        }
        if backwards {
            mean.reverse();
            weight.reverse();
        }
        if total > 0.0 {
            self.min = self.min.min(mean[0]);
            self.max = self.max.max(mean[mean.len() - 1]);
        }
        self.mean = mean;
        self.weight = weight;
    }

    /// The estimated value at quantile `q` (0 to 1); `NaN` for an empty digest.
    pub fn quantile(&mut self, q: f64) -> f64 {
        self.merge_new_values(false, self.compression);
        let (mean, weight) = (&self.mean, &self.weight);
        let n = mean.len();
        match n {
            0 => return f64::NAN,
            1 => return mean[0],
            _ => {}
        }
        let total = self.total_weight;
        let index = q * total;
        if index < 1.0 {
            return self.min;
        }
        if weight[0] > 1.0 && index < weight[0] / 2.0 {
            return self.min + (index - 1.0) / (weight[0] / 2.0 - 1.0) * (mean[0] - self.min);
        }
        if index > total - 1.0 {
            return self.max;
        }
        if weight[n - 1] > 1.0 && total - index <= weight[n - 1] / 2.0 {
            return self.max
                - (total - index - 1.0) / (weight[n - 1] / 2.0 - 1.0) * (self.max - mean[n - 1]);
        }
        // Weights are whole numbers of at least 1, so `<= 1.0` is the original's `== 1`.
        let mut so_far = weight[0] / 2.0;
        for i in 0..n - 1 {
            let dw = f64::midpoint(weight[i], weight[i + 1]);
            if so_far + dw > index {
                let mut left_unit = 0.0;
                if weight[i] <= 1.0 {
                    if index - so_far < 0.5 {
                        return mean[i];
                    }
                    left_unit = 0.5;
                }
                let mut right_unit = 0.0;
                if weight[i + 1] <= 1.0 {
                    if so_far + dw - index <= 0.5 {
                        return mean[i + 1];
                    }
                    right_unit = 0.5;
                }
                let z1 = index - so_far - left_unit;
                let z2 = so_far + dw - index - right_unit;
                return weighted_average(mean[i], z2, mean[i + 1], z1);
            }
            so_far += dw;
        }
        let z1 = index - total - weight[n - 1] / 2.0;
        let z2 = weight[n - 1] / 2.0 - z1;
        weighted_average(mean[n - 1], z1, self.max, z2)
    }

    /// Merges the values not merged yet, as OpenSearch does when it orders a shard's buckets by a percentile: the
    /// digest it then sends differs a little.
    pub fn settle(&mut self) {
        self.merge_new_values(false, self.compression);
    }

    /// The estimated part of the values below `x`, a half of those at it included; `NaN` for an empty digest.
    pub fn cdf(&mut self, x: f64) -> f64 {
        self.settle();
        let (mean, weight) = (&self.mean, &self.weight);
        let total = self.total_weight;
        let n = mean.len();
        if n == 0 {
            return f64::NAN;
        }
        if x < self.min {
            return 0.0;
        }
        if x > self.max {
            return 1.0;
        }
        if n == 1 {
            // The least and the greatest value are the same, and `x` with them.
            return 0.5;
        }
        // The least and the greatest value are known to be one value each.
        if x < mean[0] {
            return if x <= self.min {
                0.5 / total
            } else {
                let part = (x - self.min) / (mean[0] - self.min);
                (1.0 + part * (weight[0] / 2.0 - 1.0)) / total
            };
        }
        if x > mean[n - 1] {
            return if x >= self.max {
                1.0 - 0.5 / total
            } else {
                let part = (self.max - x) / (self.max - mean[n - 1]);
                1.0 - (1.0 + part * (weight[n - 1] / 2.0 - 1.0)) / total
            };
        }
        // The centroids below `x`, those at it, and else the two around it.
        let below = mean.partition_point(|mean| *mean < x);
        let past = mean.partition_point(|mean| *mean <= x);
        if below < past {
            let before: f64 = weight[..below].iter().sum();
            let at: f64 = weight[below..past].iter().sum();
            return (before + at / 2.0) / total;
        }
        let left = below - 1;
        let before: f64 = weight[..left].iter().sum();
        // A centroid of one value has all its weight at that value. Weights are whole, as in `quantile`.
        let (is_left_one, is_right_one) = (weight[left] <= 1.0, weight[below] <= 1.0);
        if is_left_one && is_right_one {
            return (before + 1.0) / total;
        }
        let spared = if is_left_one { 0.5 } else { 0.0 };
        let between = f64::midpoint(weight[left], weight[below])
            - if is_left_one || is_right_one {
                0.5
            } else {
                0.0
            };
        let base = before + weight[left] / 2.0 + spared;
        (base + between * (x - mean[left]) / (mean[below] - mean[left])) / total
    }
}

/// OpenSearch's percentiles result: each shard's digest added centroid by centroid into a fresh one of `compression`
/// (`AbstractInternalTDigestPercentiles.reduce`).
#[must_use]
pub fn reduce(shards: &mut [Digest], compression: f64) -> Digest {
    let mut merged = Digest::new(compression);
    for shard in shards {
        for (mean, weight) in shard.centroids() {
            merged.add(mean, weight);
        }
    }
    merged
}

/// The digest `percentiles` shows of `shards`: OpenSearch reduces the results of several shards as they come in, and
/// what that gives once more at the end.
#[must_use]
pub fn reduce_twice(shards: &mut [Digest], compression: f64) -> Digest {
    let once = reduce(shards, compression);
    if shards.len() > 1 {
        reduce(&mut [once], compression)
    } else {
        once
    }
}

fn weighted_average(x1: f64, w1: f64, x2: f64, w2: f64) -> f64 {
    let (x1, w1, x2, w2) = if x1 <= x2 {
        (x1, w1, x2, w2)
    } else {
        (x2, w2, x1, w1)
    };
    let x = (x1 * w1 + x2 * w2) / (w1 + w2);
    x.min(x2).max(x1)
}

/// A small positive `f64` as a count.
fn whole(value: f64) -> usize {
    format!("{value:.0}").parse().unwrap_or(0)
}

#[cfg(test)]
mod tests;

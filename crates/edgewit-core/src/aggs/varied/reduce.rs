//! From the clusters that all shards found to the buckets that show, as OpenSearch reduces them.

use std::{cmp::Ordering, collections::BTreeSet};

use super::{Cluster, Clusters, Varied, count};
use crate::{
    aggs::{request::Agg, state::Bucket},
    stop::Pace,
};

/// A bucket to show: its least number, the average of all, the greatest one, and what is in it.
pub struct Shown {
    pub min: f64,
    pub key: f64,
    pub max: f64,
    pub bucket: Bucket,
}

/// Neighbours that become one bucket: how many clusters, their average and their documents.
struct Group {
    clusters: usize,
    centre: f64,
    size: f64,
    before: Option<usize>,
    after: Option<usize>,
}

/// What `found` shows, by the least number.
#[must_use]
pub fn shown(agg: &Agg, asked: &Varied, found: Clusters) -> Vec<Shown> {
    let clusters = if found.is_reduced {
        found.all
    } else {
        shard(agg, asked, found)
    };
    let buckets = grouped(fewer(agg, asked, clusters), |last, next| {
        last.min.total_cmp(&next.min).is_eq()
    });
    let mut shown: Vec<Shown> = Vec::new();
    for mut same in buckets {
        same.reverse();
        let one = one_of(same, agg);
        let mut next = Shown {
            min: one.min,
            key: one.centre,
            max: one.max,
            bucket: one.bucket,
        };
        // Buckets do not overlap: they meet halfway.
        if let Some(last) = shown.last_mut().filter(|last| next.min < last.max) {
            next.min = f64::midpoint(last.max, next.min);
            last.max = next.min;
        }
        shown.push(next);
    }
    shown
}

/// The clusters of one shard, as few as the buckets asked for: OpenSearch joins those of its threads, also of a single
/// one, before it sends them.
pub(super) fn shard(agg: &Agg, asked: &Varied, mut found: Clusters) -> Vec<Cluster> {
    if found.is_joined {
        return found.all;
    }
    found.settle(agg, asked);
    fewer(agg, asked, found.all)
}

/// `clusters` joined until they are few enough, by their centres.
fn fewer(agg: &Agg, asked: &Varied, mut clusters: Vec<Cluster>) -> Vec<Cluster> {
    clusters.sort_by(|one, other| one.centre.total_cmp(&other.centre));
    let clusters = grouped(clusters, |last, next| {
        last.centre.total_cmp(&next.centre).is_eq()
    });
    let clusters: Vec<Cluster> = clusters.into_iter().map(|same| joined(same, agg)).collect();

    let sizes = nearest(&clusters, asked.buckets);
    let mut clusters = clusters.into_iter();
    let buckets = sizes.into_iter().map(|size| {
        // OpenSearch adds a bucket's clusters from the last to the first, which decides how its sums round.
        let mut some: Vec<Cluster> = clusters.by_ref().take(size).collect();
        some.reverse();
        one_of(some, agg)
    });
    buckets.collect()
}

/// `clusters` in groups of neighbours that are the `same`.
fn grouped(clusters: Vec<Cluster>, same: impl Fn(&Cluster, &Cluster) -> bool) -> Vec<Vec<Cluster>> {
    let mut groups: Vec<Vec<Cluster>> = Vec::new();
    for cluster in clusters {
        match groups.last_mut() {
            Some(group) if group.last().is_some_and(|last| same(last, &cluster)) => {
                group.push(cluster);
            }
            _ => groups.push(vec![cluster]),
        }
    }
    groups
}

/// `clusters` as one; a single one stays as it is.
fn one_of(mut clusters: Vec<Cluster>, agg: &Agg) -> Cluster {
    if clusters.len() == 1
        && let Some(one) = clusters.pop()
    {
        return one;
    }
    joined(clusters, agg)
}

/// `clusters`, at least one, added up into one.
fn joined(clusters: Vec<Cluster>, agg: &Agg) -> Cluster {
    let mut all = Cluster {
        min: f64::INFINITY,
        max: f64::NEG_INFINITY,
        centre: 0.0,
        bucket: Bucket::new(&agg.subs, false),
    };
    for one in clusters {
        all.min = all.min.min(one.min);
        all.max = all.max.max(one.max);
        all.centre += count(one.bucket.count) * one.centre;
        all.bucket.merge(one.bucket, agg);
    }
    all.centre /= count(all.bucket.count);
    all
}

/// How many of `clusters`, one after the other, go into each bucket so that there are `wanted` at most: the two nearest
/// are joined again and again, the first two of those as near.
fn nearest(clusters: &[Cluster], wanted: usize) -> Vec<usize> {
    // A group is where its first cluster was. One joined to the group before it has no clusters any more.
    let mut groups: Vec<Group> = clusters
        .iter()
        .enumerate()
        .map(|(place, one)| Group {
            clusters: 1,
            centre: one.centre,
            size: count(one.bucket.count),
            before: place.checked_sub(1),
            after: Some(place + 1).filter(|after| *after < clusters.len()),
        })
        .collect();
    let mut gaps: BTreeSet<Gap> = (0..groups.len())
        .filter_map(|place| gap(&groups, place))
        .collect();
    let mut pace = Pace::default();
    // Without time left to show the buckets, any do.
    while gaps.len() >= wanted.max(1) && !pace.late() {
        let Some(Gap(_, first)) = gaps.pop_first() else {
            break;
        };
        let Some(next) = groups[first].after else {
            continue;
        };
        let before = groups[first].before;
        for stale in [Some(next), before].into_iter().flatten() {
            if let Some(stale) = gap(&groups, stale) {
                gaps.remove(&stale);
            }
        }
        let (size, centre) = (groups[next].size, groups[next].centre);
        let (joined, after) = (
            std::mem::take(&mut groups[next].clusters),
            groups[next].after,
        );
        let one = &mut groups[first];
        one.centre = (one.centre * one.size + centre * size) / (one.size + size);
        one.size += size;
        one.clusters += joined;
        one.after = after;
        if let Some(after) = after {
            groups[after].before = Some(first);
        }
        let changed = [Some(first), before].into_iter().flatten();
        gaps.extend(changed.filter_map(|first| gap(&groups, first)));
    }
    let sizes = groups.iter().map(|group| group.clusters);
    sizes.filter(|size| *size > 0).collect()
}

/// How far the group at a place is from the one after it, the nearest first.
struct Gap(f64, usize);

/// The gap after the group at `place`, unless it is the last.
fn gap(groups: &[Group], place: usize) -> Option<Gap> {
    let distance = groups[groups[place].after?].centre - groups[place].centre;
    // Two infinite centres are no distance apart that could be compared.
    let is_known = distance < f64::INFINITY;
    Some(Gap(if is_known { distance } else { f64::INFINITY }, place))
}

impl Ord for Gap {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

impl PartialOrd for Gap {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Gap {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Gap {}

#[cfg(test)]
mod tests;

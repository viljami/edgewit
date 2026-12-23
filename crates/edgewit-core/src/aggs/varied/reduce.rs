//! From the clusters that all shards found to the buckets that show, as OpenSearch reduces them.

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
/// are joined again and again.
fn nearest(clusters: &[Cluster], wanted: usize) -> Vec<usize> {
    let mut groups: Vec<Group> = clusters
        .iter()
        .map(|one| Group {
            clusters: 1,
            centre: one.centre,
            size: count(one.bucket.count),
        })
        .collect();
    let mut pace = Pace::default();
    while groups.len() > wanted {
        let mut closest = (f64::INFINITY, 0);
        for (place, pair) in groups.windows(2).enumerate() {
            let distance = pair[1].centre - pair[0].centre;
            if distance < closest.0 {
                closest = (distance, place);
            }
            if pace.late() {
                // The search has no time left to show the buckets.
                return groups.iter().map(|group| group.clusters).collect();
            }
        }
        let other = groups.remove(closest.1 + 1);
        let one = &mut groups[closest.1];
        let size = one.size + other.size;
        one.centre = (one.centre * one.size + other.centre * other.size) / size;
        one.size = size;
        one.clusters += other.clusters;
    }
    groups.iter().map(|group| group.clusters).collect()
}

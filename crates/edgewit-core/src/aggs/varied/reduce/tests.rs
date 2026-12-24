use super::{super::Cluster, nearest};
use crate::aggs::state::Bucket;

fn clusters(centres: &[i32]) -> Vec<Cluster> {
    let mut centres = centres.to_vec();
    centres.sort_unstable();
    centres.dedup();
    let cluster = |(place, centre): (usize, i32)| Cluster {
        min: f64::from(centre),
        max: f64::from(centre),
        centre: f64::from(centre),
        bucket: Bucket {
            count: u64::try_from(place % 3 + 1).unwrap(),
            subs: Vec::new(),
        },
    };
    centres.into_iter().enumerate().map(cluster).collect()
}

/// As OpenSearch looks: at every pair before each join.
fn slowly(clusters: &[Cluster], wanted: usize) -> Vec<usize> {
    let of = |one: &Cluster| (1, one.centre, super::count(one.bucket.count));
    let mut groups: Vec<(usize, f64, f64)> = clusters.iter().map(of).collect();
    while groups.len() > wanted {
        let distance = |place: &usize| groups[place + 1].1 - groups[*place].1;
        let closest = (0..groups.len() - 1)
            .min_by(|one, other| distance(one).total_cmp(&distance(other)))
            .unwrap();
        let (more, centre, size) = groups.remove(closest + 1);
        let one = &mut groups[closest];
        one.1 = (one.1 * one.2 + centre * size) / (one.2 + size);
        one.2 += size;
        one.0 += more;
    }
    groups.iter().map(|group| group.0).collect()
}

/// Numbers that look random and are the same in each run.
fn numbers(seed: i32) -> impl Iterator<Item = i32> {
    std::iter::successors(Some(seed), |last| Some((last * 421 + 1663) % 7875))
}

#[test]
fn the_nearest_two_are_joined_until_few_are_left() {
    for seed in 0..200 {
        let length = usize::try_from(seed % 60 + 1).unwrap();
        let centres: Vec<i32> = numbers(seed).take(length).map(|n| n % 100).collect();
        let clusters = clusters(&centres);
        for wanted in [1, 2, 5, 12] {
            assert_eq!(
                nearest(&clusters, wanted),
                slowly(&clusters, wanted),
                "{centres:?}"
            );
        }
    }
}

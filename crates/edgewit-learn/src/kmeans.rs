//! k-means: groups of rows that lie close together.
//!
//! OpenSearch starts from random points and seeds them with the clock, so that two runs give other groups. Here the
//! start is spread over the rows (k-means++) with a fixed seed: the same rows give the same groups, numbered in the
//! order in which the rows first use them.

use std::collections::BTreeMap;

use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Fault,
    algorithm::Wanted,
    frame::{Cell, Frame, Table},
    parameters::{self, whole},
    random::Random,
};

/// How far two points are from each other.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Distance {
    #[default]
    Euclidean,
    Cosine,
    L1,
}

impl Distance {
    fn named(name: &str) -> Result<Self, Fault> {
        match name {
            "EUCLIDEAN" => Ok(Self::Euclidean),
            "COSINE" => Ok(Self::Cosine),
            "L1" => Ok(Self::L1),
            _ => Err(Fault::argument("Wrong distance type")),
        }
    }

    fn between(self, one: &[f64], other: &[f64]) -> f64 {
        let pairs = || one.iter().zip(other);
        match self {
            Self::Euclidean => pairs().map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt(),
            Self::L1 => pairs().map(|(a, b)| (a - b).abs()).sum(),
            Self::Cosine => {
                let length = |point: &[f64]| point.iter().map(|x| x * x).sum::<f64>().sqrt();
                let lengths = length(one) * length(other);
                if lengths > 0.0 {
                    1.0 - pairs().map(|(a, b)| a * b).sum::<f64>() / lengths
                } else {
                    1.0
                }
            }
        }
    }

    /// The nearest of `centres` to `row`, and how far it is.
    fn nearest(self, centres: &[Vec<f64>], row: &[f64]) -> (usize, f64) {
        let distances = centres.iter().map(|centre| self.between(centre, row));
        let nearest = distances
            .enumerate()
            .min_by(|(_, a), (_, b)| a.total_cmp(b));
        nearest.unwrap_or((0, f64::INFINITY))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parameters {
    centroids: Option<i32>,
    iterations: Option<i32>,
    distance: Distance,
}

impl Parameters {
    pub(crate) fn read(given: Option<&Value>) -> Result<Self, Fault> {
        let fields = parameters::read(given)?;
        let distance = parameters::text(fields, "distance_type");
        Ok(Self {
            centroids: whole(fields, "centroids")?,
            iterations: whole(fields, "iterations")?,
            distance: distance.map_or(Ok(Distance::default()), |name| Distance::named(&name))?,
        })
    }

    pub(crate) fn check(&self) -> Result<(), Fault> {
        let is_used = |number: Option<i32>| number.is_none_or(|number| number > 0);
        if !is_used(self.centroids) {
            return Err(Fault::parameter("KMEANS", "K should be positive."));
        }
        if !is_used(self.iterations) {
            return Err(Fault::parameter("KMEANS", "Iterations should be positive."));
        }
        Ok(())
    }

    fn groups(&self) -> usize {
        self.centroids
            .and_then(|number| number.try_into().ok())
            .unwrap_or(2)
    }
}

/// The groups that were found: a centre for each.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Model {
    features: Vec<String>,
    centres: Vec<Vec<f64>>,
    distance: Distance,
}

/// Rows of `rows` that lie far from each other, at most `count`; fewer when there are not so many different rows.
fn spread(rows: &[Vec<f64>], count: usize, distance: Distance, wanted: Wanted) -> Vec<Vec<f64>> {
    let mut random = Random::new(12_345);
    let mut centres: Vec<Vec<f64>> = rows.first().cloned().into_iter().collect();
    let mut nearest = vec![f64::INFINITY; rows.len()];
    while centres.len() < count && wanted() {
        let Some(last) = centres.last() else { break };
        for (near, row) in nearest.iter_mut().zip(rows) {
            *near = near.min(distance.between(last, row).max(0.0).powi(2));
        }
        let mut place = random.share() * nearest.iter().sum::<f64>();
        let next = nearest.iter().zip(rows).filter(|(near, _)| **near > 0.0);
        let mut chosen = None;
        for (near, row) in next {
            chosen = Some(row);
            place -= near;
            if place < 0.0 {
                break;
            }
        }
        let Some(row) = chosen else { break };
        centres.push(row.clone());
    }
    centres
}

/// The middle of each group; a group without rows keeps its centre.
fn move_to_the_middle(centres: &mut [Vec<f64>], rows: &[Vec<f64>], groups: &[usize]) {
    let mut sums = vec![(0_u32, Vec::new()); centres.len()];
    for (row, group) in rows.iter().zip(groups) {
        let (count, sum) = &mut sums[*group];
        *count += 1;
        sum.resize(row.len(), 0.0);
        for (total, x) in sum.iter_mut().zip(row) {
            *total += x;
        }
    }
    for (centre, (count, mut sum)) in centres.iter_mut().zip(sums) {
        if count > 0 {
            for total in &mut sum {
                *total /= f64::from(count);
            }
            *centre = sum;
        }
    }
}

impl Model {
    /// The groups in `table`. When the work is no longer wanted, they are those found so far.
    pub(crate) fn train(table: &Table, parameters: &Parameters, wanted: Wanted) -> Self {
        let distance = parameters.distance;
        let mut centres = spread(&table.rows, parameters.groups(), distance, wanted);
        let mut groups = vec![usize::MAX; table.rows.len()];
        for _ in 0..parameters.iterations.unwrap_or(10) {
            let mut is_settled = true;
            for (group, row) in groups.iter_mut().zip(&table.rows) {
                let (nearest, _) = distance.nearest(&centres, row);
                is_settled &= nearest == *group;
                *group = nearest;
                if !wanted() {
                    break;
                }
            }
            if is_settled || !wanted() {
                break;
            }
            move_to_the_middle(&mut centres, &table.rows, &groups);
        }
        let mut order = BTreeMap::new();
        for row in &table.rows {
            let next = order.len();
            order
                .entry(distance.nearest(&centres, row).0)
                .or_insert(next);
        }
        let mut used: Vec<(usize, Vec<f64>)> = centres
            .into_iter()
            .enumerate()
            .filter_map(|(old, centre)| Some((*order.get(&old)?, centre)))
            .collect();
        used.sort_unstable_by_key(|(number, _)| *number);
        Self {
            features: table.names.clone(),
            centres: used.into_iter().map(|(_, centre)| centre).collect(),
            distance,
        }
    }

    /// The model, unless the sum of its rows went beyond what a number can hold.
    pub(crate) fn checked(self) -> Result<Self, Fault> {
        if self.centres.iter().flatten().all(|value| value.is_finite()) {
            return Ok(self);
        }
        Err(Fault::argument("The numbers are too large to be added up"))
    }

    pub(crate) fn predict(&self, table: &Table) -> Result<Frame, Fault> {
        let places = table.places(&self.features)?;
        let rows = table.rows.iter().map(|row| {
            let known = places.iter().map(|place| place.map_or(0.0, |at| row[at]));
            let row: Vec<f64> = known.collect();
            let (group, _) = self.distance.nearest(&self.centres, &row);
            vec![Cell::Whole("INTEGER", group.as_())]
        });
        Ok(Frame {
            columns: vec![("ClusterID".to_owned(), "INTEGER")],
            rows: rows.collect(),
        })
    }
}

#[cfg(test)]
mod tests;

//! `rcf_summarize`: groups of rows, as many as there are, but not more than asked. It is the summary of Amazon's [Random
//! Cut Forest] library (Apache-2.0): groups that lie close to each other become one, and the largest is number 0.
//!
//! [Random Cut Forest]: https://github.com/aws/random-cut-forest-by-aws

mod group;

use edgewit_forest::Random;
use num_traits::AsPrimitive;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::group::{Group, Point, assign};
use crate::{
    Fault,
    algorithm::Wanted,
    frame::{Cell, Frame, Table},
    parameters::{self, flag, whole},
};

/// How many groups there may be, less one.
const MOST: usize = 100;
/// Of more rows than this, a part is looked at.
const ROWS: usize = 5_000;
/// Groups are one when their radii are more than this part of the way between them.
const CLOSE: f64 = 0.8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Distance {
    L1,
    #[default]
    L2,
}

impl Distance {
    fn named(name: &str) -> Result<Self, Fault> {
        match name.to_uppercase().as_str() {
            "L1" => Ok(Self::L1),
            "L2" => Ok(Self::L2),
            _ => Err(Fault::argument("Wrong distance type")),
        }
    }

    fn between(self, one: &[f32], other: &[f32]) -> f64 {
        let gaps = one.iter().zip(other).map(|(a, b)| f64::from((a - b).abs()));
        match self {
            Self::L1 => gaps.sum(),
            Self::L2 => gaps.map(|gap| gap * gap).sum::<f64>().sqrt(),
        }
    }
}

/// What a request may say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    most: Option<i32>,
    first: Option<i32>,
    /// Whether the rows look for their group again each time that two groups become one.
    again: bool,
    distance: Distance,
}

impl Given {
    pub(crate) fn read(given: Option<&Value>) -> Result<Self, Fault> {
        let fields = parameters::read(given)?;
        // How the work is spread over processors does not change its result.
        flag(fields, "parallel")?;
        let distance = parameters::text(fields, "distance_type");
        Ok(Self {
            most: whole(fields, "max_k")?,
            first: whole(fields, "initial_k")?,
            again: flag(fields, "phase1_reassign")?.unwrap_or(fields.is_none()),
            distance: distance.map_or(Ok(Distance::default()), |name| Distance::named(&name))?,
        })
    }

    pub(crate) fn check(&self) -> Result<(), Fault> {
        let is_less = |number: Option<i32>| number.is_some_and(|number| number < 1);
        let why = if is_less(self.most) {
            "max K should be positive"
        } else if is_less(self.first) {
            "initial K should be positive"
        } else {
            return Ok(());
        };
        Err(Fault::parameter("RCF_SUMMARIZE", why))
    }

    /// The most groups in the end, and the number to start from.
    fn counts(&self) -> Result<(usize, usize), Fault> {
        let most = self.most.map_or(10, AsPrimitive::as_);
        let first = self.first.map_or(most, AsPrimitive::as_);
        let why = if most >= MOST {
            "are you sure you want more elements in the summary?"
        } else if most > first {
            "initial parameter should be at least maximum allowed in final result"
        } else {
            return Ok((most, first));
        };
        Err(Fault::argument(why))
    }
}

/// The groups that were found: a middle for each, the largest group first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    columns: Vec<String>,
    middles: Vec<Vec<f32>>,
    distance: Distance,
}

/// `rows` as points; when they are many, some of them, which count for the others.
fn sampled(rows: Vec<Vec<f32>>, random: &mut Random) -> Vec<Point> {
    let all = rows.len();
    let mut random = Random::new(random.long());
    let part: f64 = if all < ROWS {
        1.0
    } else {
        let (some, all): (f64, f64) = (ROWS.as_(), all.as_());
        let part: f32 = (some / all).as_();
        part.into()
    };
    let weight: f32 = (1.0 / part).as_();
    let rows = rows
        .into_iter()
        .filter(|_| part >= 1.0 || random.double() < part);
    rows.map(|place| Point { place, weight }).collect()
}

/// The groups to start from.
fn begun(points: &[Point], first: usize, random: &mut Random) -> Vec<Group> {
    if points.len() < first.saturating_mul(10) {
        return points.iter().map(Group::new).collect();
    }
    let mut random = Random::new(random.long());
    let all: f64 = points.iter().map(|point| f64::from(point.weight)).sum();
    let mut pick = || {
        let mut left = random.double() * all;
        let picked = points.iter().find(|point| {
            let weight = f64::from(point.weight);
            let is_it = left <= weight;
            left -= weight;
            is_it
        });
        picked.or(points.last()).map(Group::new)
    };
    (0..2 * first).filter_map(|_| pick()).collect()
}

/// Two groups that could be one, the first before the second.
struct Pair {
    places: (usize, usize),
    distance: f64,
    /// Whether they are too close to stay two.
    is_close: bool,
}

/// The groups that should become one next.
fn pair(groups: &[Group], more: f64, distance: Distance) -> Option<Pair> {
    let mut nearest = f64::MAX;
    let mut found: Option<Pair> = None;
    let mut closest = 0.0;
    for (at, group) in groups.iter().enumerate() {
        let mut neighbour = None;
        for (other_at, other) in groups.iter().enumerate().skip(at + 1) {
            let way = distance.between(&other.middle, &group.middle);
            if way == 0.0 {
                return Some(Pair {
                    places: (at, other_at),
                    distance: 0.0,
                    is_close: true,
                });
            }
            if way < nearest {
                (nearest, neighbour) = (way, Some(other_at));
            }
            let closeness = (group.radius() + other.radius() + more) / way;
            if closeness > CLOSE && closeness > closest {
                closest = closeness;
                found = Some(Pair {
                    places: (at, other_at),
                    distance: way,
                    is_close: true,
                });
            }
        }
        if at == 0 {
            // Without others that are closer, the smallest group goes to its neighbour.
            found = neighbour.map(|other| Pair {
                places: (0, other),
                distance: nearest,
                is_close: found.is_some(),
            });
        }
    }
    found
}

/// Sorts `groups` by how much is in them, without those that are empty.
fn sort(groups: &mut Vec<Group>) {
    groups.retain(|group| group.weight != 0.0);
    groups.sort_by(|a, b| a.weight.total_cmp(&b.weight));
}

fn grouped(
    points: &[Point],
    mut groups: Vec<Group>,
    (most, again, distance): (usize, bool, Distance),
    wanted: Wanted,
) -> Vec<Group> {
    assign(points, &mut groups, distance);
    sort(&mut groups);
    if groups.len() <= most {
        return groups;
    }
    let mut more = 0.0;
    while groups.len() > 1 && wanted() {
        let count = groups.len();
        let Some(pair) = pair(&groups, more, distance) else {
            break;
        };
        if count <= most && !pair.is_close {
            break;
        }
        let gone = groups[pair.places.0].clone();
        groups[pair.places.1].absorb(&gone, distance);
        groups.remove(pair.places.0);
        if again || groups.len() <= 2 * most {
            assign(points, &mut groups, distance);
        }
        sort(&mut groups);
        if count > most && groups.len() <= most {
            more = pair.distance;
        }
    }
    groups
}

impl Summary {
    pub(crate) fn train(table: &Table, given: &Given, wanted: Wanted) -> Result<Self, Fault> {
        table.check_size()?;
        let (most, first) = given.counts()?;
        let rows = table.rows.iter();
        let rows = rows.map(|row| row.iter().map(|value| value.as_()).collect());
        let mut random = Random::new(12_345);
        let points = sampled(rows.collect(), &mut random);
        let first = begun(&points, first, &mut random);
        let how = (most, given.again, given.distance);
        let mut groups = grouped(&points, first, how, wanted);
        groups.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        Ok(Self {
            columns: table.names.clone(),
            middles: groups.into_iter().map(|group| group.middle).collect(),
            distance: given.distance,
        })
    }

    pub(crate) fn predict(&self, table: &Table) -> Result<Frame, Fault> {
        table.check_size()?;
        let places = table.like(&self.columns)?;
        let rows = table.rows.iter().map(|row| {
            let row: Vec<f32> = places.iter().map(|at| row[*at].as_()).collect();
            let ways = self.middles.iter();
            let ways = ways.map(|middle| self.distance.between(&row, middle));
            let nearest = ways.enumerate().min_by(|(_, a), (_, b)| a.total_cmp(b));
            let group = nearest.map_or(0, |(at, _)| at.as_());
            vec![Cell::Whole("INTEGER", group)]
        });
        Ok(Frame {
            columns: vec![("ClusterID".to_owned(), "INTEGER")],
            rows: rows.collect(),
        })
    }
}

#[cfg(test)]
mod tests;

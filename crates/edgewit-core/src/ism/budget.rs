//! The disk budget of a policy (ADR 0158): two transition conditions of Edgewit's own. `max_total_size` lets the oldest
//! indices of a policy go on, usually to be deleted, while all of them together take more than a size;
//! `min_free_disk` does while a disk has too little space left. The index that is written to never goes.

use std::collections::BTreeMap;

use serde_json::Value;

use super::parse::invalid;
use crate::{
    catalog::IndexMeta,
    engine::Engine,
    error::{ErrorKind, IndexError},
    units,
};

/// The release that brought the conditions.
pub const SINCE: (u64, u64) = (7, 14);

/// What the indices take on one node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Storage {
    /// The size of the disk and the bytes free there; `None` when they cannot be read.
    pub disk: Option<(u64, u64)>,
    /// The bytes of each index's copies on this node, by index uuid.
    pub indices: BTreeMap<String, u64>,
}

/// The disks that hold the indices.
pub trait Disks {
    /// Every data node's, as they are now.
    ///
    /// # Errors
    ///
    /// Why they cannot be read.
    fn storage(&self) -> Result<Vec<Storage>, String>;
}

/// An index of a policy.
#[derive(Debug, Clone)]
struct Member {
    uuid: String,
    policy: String,
    /// It is written to, or the newest of its policy: it stays.
    stays: bool,
    /// Its policy goes on: it may still be deleted.
    goes_on: bool,
}

/// What the managed indices take.
#[derive(Debug)]
pub(super) struct Usage {
    nodes: Vec<Storage>,
    /// The oldest first.
    members: Vec<Member>,
}

/// Whether a condition is met, and the figure it looked at.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Found {
    pub met: bool,
    pub current: Option<u64>,
}

impl Usage {
    /// That of the indices the policies of `engine` manage, on `disks`.
    pub(super) fn of(engine: &Engine, disks: &(impl Disks + ?Sized)) -> Result<Self, IndexError> {
        let nodes = disks.storage().map_err(|reason| {
            let reason = format!("the disks cannot be read: {reason}");
            IndexError::of(ErrorKind::IoException, reason)
        })?;
        let mut managed: Vec<_> = engine
            .ism()
            .all_managed()?
            .into_iter()
            .filter_map(|(name, entry)| {
                let meta = engine.catalog().get(&name)?;
                (meta.uuid == entry.uuid).then_some((meta, entry))
            })
            .collect();
        managed.sort_by(|(one, _), (other, _)| {
            (one.creation_date, &one.name).cmp(&(other.creation_date, &other.name))
        });
        let mut newest = BTreeMap::new();
        for (meta, entry) in &managed {
            newest.insert(entry.policy_id.clone(), meta.uuid.clone());
        }
        let members = managed
            .into_iter()
            .map(|(meta, entry)| Member {
                stays: newest.get(&entry.policy_id) == Some(&meta.uuid)
                    || is_written(engine, &meta),
                goes_on: !entry.failed && !entry.policy_completed,
                uuid: meta.uuid,
                policy: entry.policy_id,
            })
            .collect();
        Ok(Self { nodes, members })
    }

    fn members(&self, policy: &str) -> impl DoubleEndedIterator<Item = &Member> {
        self.members
            .iter()
            .filter(move |member| member.policy == policy)
    }

    /// Whether index `uuid` is one that `policy` has no room for: with the newer ones it takes more than `limit`.
    /// The figure is what all of them take.
    pub(super) fn over_total(&self, policy: &str, uuid: &str, limit: &str) -> Found {
        let size = |member: &Member| -> u64 {
            let sizes = self.nodes.iter();
            sizes
                .filter_map(|node| node.indices.get(&member.uuid))
                .sum()
        };
        let limit = units::bytes(limit).unwrap_or(u64::MAX);
        let mut total = 0;
        let mut met = false;
        for member in self.members(policy).rev() {
            total += size(member);
            met |= member.uuid == uuid && !member.stays && total > limit;
        }
        Found {
            met,
            current: Some(total),
        }
    }

    /// Whether index `uuid` must go so that a disk that holds it has `least` free: deleting the older ones of `policy`
    /// is not enough. The figure is the smallest free space of a disk.
    pub(super) fn short_of_free(&self, policy: &str, uuid: &str, least: &str) -> Found {
        let mut met = false;
        for node in &self.nodes {
            let Some((total, free)) = node.disk else {
                continue;
            };
            // More than the disk holds is never reached: that would delete everything.
            let wanted = least_free(least, total).filter(|wanted| *wanted < total);
            let short = wanted.map_or(0, |wanted| wanted.saturating_sub(free));
            let mut freed = 0;
            for member in self.members(policy).filter(|member| !member.stays) {
                let size = node.indices.get(&member.uuid).copied().unwrap_or(0);
                if member.uuid == uuid {
                    met |= size > 0 && freed < short;
                    break;
                }
                if member.goes_on {
                    freed += size;
                }
            }
        }
        let free = self.nodes.iter().filter_map(|node| Some(node.disk?.1));
        Found {
            met,
            current: free.min(),
        }
    }
}

/// Whether clients write to the index of `meta` through its data stream or an alias.
fn is_written(engine: &Engine, meta: &IndexMeta) -> bool {
    let flagged = meta.aliases.iter();
    let flagged = flagged.filter(|(_, alias)| alias.is_write_index == Some(true));
    meta.stream()
        .into_iter()
        .chain(meta.settings.rollover_alias.as_deref())
        .chain(flagged.map(|(name, _)| name.as_str()))
        .any(|name| {
            let written = engine.catalog().write_index(name);
            written.is_ok_and(|index| index == meta.name)
        })
}

/// The bytes that `least`, a size or a percentage, asks for on a disk of `total` bytes.
fn least_free(least: &str, total: u64) -> Option<u64> {
    match least.trim().strip_suffix('%') {
        Some(percent) => {
            let hundredths = hundredths(percent)?;
            let bytes = u128::from(total) * u128::from(hundredths) / 10_000;
            u64::try_from(bytes).ok()
        }
        None => units::bytes(least),
    }
}

/// A percentage below 100 with up to two decimals, in hundredths.
fn hundredths(percent: &str) -> Option<u32> {
    let (whole, part) = percent
        .trim()
        .split_once('.')
        .unwrap_or((percent.trim(), "0"));
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(whole) || !digits(part) || part.len() > 2 {
        return None;
    }
    let part: u32 = format!("{part:0<2}").parse().ok()?;
    let whole: u32 = whole.parse().ok().filter(|whole| *whole < 100)?;
    Some(whole * 100 + part)
}

/// The value of `min_free_disk`.
///
/// # Errors
///
/// 400 for one that is neither a size nor a percentage below 100.
pub(super) fn free(key: &str, value: &Value) -> Result<String, IndexError> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    if least_free(&text, 0).is_some() {
        return Ok(text);
    }
    Err(invalid(format!(
        "failed to parse setting [{key}] with value [{text}] as a size in bytes or a percentage below 100"
    )))
}

#[cfg(test)]
mod tests;

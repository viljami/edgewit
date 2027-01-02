//! Disk-aware allocation (ADR 0054): OpenSearch's disk watermarks and how full each data node's disk is. A watermark
//! is a share of the disk used (`85%`, or the ratio `0.85`) or an amount that must stay free (`50gb`). A node whose
//! disk is above the low watermark gets no new replica, above the high one no new copy at all.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The setting names, as OpenSearch spells them.
pub const ENABLED: &str = "cluster.routing.allocation.disk.threshold_enabled";
pub const LOW: &str = "cluster.routing.allocation.disk.watermark.low";
pub const HIGH: &str = "cluster.routing.allocation.disk.watermark.high";
pub const FLOOD_STAGE: &str = "cluster.routing.allocation.disk.watermark.flood_stage";

/// Parts per million: the unit of a used share.
const MILLION: u64 = 1_000_000;

/// One watermark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Watermark {
    /// The disk is above it when more than this share, in parts per million, is used.
    UsedPpm(u64),
    /// The disk is above it when less than this many bytes are free.
    FreeBytes(u64),
}

impl Watermark {
    /// `text` as OpenSearch reads a watermark: a percentage, then a ratio, then a byte size.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::share(text).or_else(|| edgewit_core::units::bytes(text).map(Self::FreeBytes))
    }

    /// `text` as a percentage (`85%`, `85.5%`) or a ratio (`0.85`), in parts per million used.
    fn share(text: &str) -> Option<Self> {
        let ppm = match text.strip_suffix('%') {
            Some(percent) => fixed(percent, 4)?,
            None => fixed(text, 6)?,
        };
        (ppm <= MILLION).then_some(Self::UsedPpm(ppm))
    }

    /// Whether `disk` is above this watermark.
    #[must_use]
    pub fn exceeded_by(self, disk: &DiskUsage) -> bool {
        match self {
            Self::UsedPpm(limit) => disk.used_ppm() > limit,
            Self::FreeBytes(limit) => disk.free < limit,
        }
    }

    /// The bytes `disk` can take before it is above this watermark.
    #[must_use]
    pub fn room(self, disk: &DiskUsage) -> u64 {
        let kept = match self {
            Self::UsedPpm(limit) => {
                let kept = u128::from(disk.total) * u128::from(MILLION.saturating_sub(limit));
                u64::try_from(kept / u128::from(MILLION)).unwrap_or(u64::MAX)
            }
            Self::FreeBytes(limit) => limit,
        };
        disk.free.saturating_sub(kept)
    }
}

/// A decimal number such as `85` or `0.855` times ten to the `places`; digits past them are dropped.
fn fixed(text: &str, places: u32) -> Option<u64> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() && fraction.is_empty() || !digits(whole) || !digits(fraction) {
        return None;
    }
    let scale = 10u64.pow(places);
    let whole: u64 = if whole.is_empty() {
        0
    } else {
        whole.parse().ok()?
    };
    let kept = &fraction[..fraction.len().min(places as usize)];
    let fraction: u64 = if kept.is_empty() {
        0
    } else {
        kept.parse().ok()?
    };
    let fraction = fraction * 10u64.pow(places - u32::try_from(kept.len()).ok()?);
    whole.checked_mul(scale)?.checked_add(fraction)
}

/// The disk of one node: its size and what is free to use, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskUsage {
    pub total: u64,
    pub free: u64,
}

impl DiskUsage {
    /// The share used, in parts per million; none of an empty disk.
    #[must_use]
    pub fn used_ppm(&self) -> u64 {
        if self.total == 0 {
            return 0;
        }
        let used = u128::from(self.total.saturating_sub(self.free)) * u128::from(MILLION);
        u64::try_from(used / u128::from(self.total)).unwrap_or(MILLION)
    }
}

/// How full a disk is, by the watermarks it is above.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Below,
    Low,
    High,
    FloodStage,
}

/// The watermarks in force, as the cluster settings set them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thresholds {
    pub enabled: bool,
    pub low: Watermark,
    pub high: Watermark,
    pub flood_stage: Watermark,
}

impl Default for Thresholds {
    /// OpenSearch's defaults: on, at 85%, 90% and 95% used.
    fn default() -> Self {
        Self {
            enabled: true,
            low: Watermark::UsedPpm(850_000),
            high: Watermark::UsedPpm(900_000),
            flood_stage: Watermark::UsedPpm(950_000),
        }
    }
}

impl Thresholds {
    /// The watermarks `get` names by setting, the defaults for those it does not name.
    #[must_use]
    pub fn from_settings<S: AsRef<str>>(get: impl Fn(&str) -> Option<S>) -> Self {
        let default = Self::default();
        let mark = |name, fallback| {
            get(name)
                .and_then(|text| Watermark::parse(text.as_ref()))
                .unwrap_or(fallback)
        };
        Self {
            enabled: get(ENABLED).is_none_or(|text| text.as_ref() != "false"),
            low: mark(LOW, default.low),
            high: mark(HIGH, default.high),
            flood_stage: mark(FLOOD_STAGE, default.flood_stage),
        }
    }

    /// OpenSearch's checks across the three: all shares or all byte sizes, each no laxer than the next.
    ///
    /// # Errors
    ///
    /// OpenSearch's message for the first check that fails.
    pub fn check(low: &str, high: &str, flood_stage: &str) -> Result<(), String> {
        match [low, high, flood_stage].map(Watermark::parse) {
            [
                Some(Watermark::UsedPpm(l)),
                Some(Watermark::UsedPpm(h)),
                Some(Watermark::UsedPpm(f)),
            ] => {
                if l > h {
                    Err(format!(
                        "low disk watermark [{low}] more than high disk watermark [{high}]"
                    ))
                } else if h > f {
                    Err(format!(
                        "high disk watermark [{high}] more than flood stage disk watermark [{flood_stage}]"
                    ))
                } else {
                    Ok(())
                }
            }
            [
                Some(Watermark::FreeBytes(l)),
                Some(Watermark::FreeBytes(h)),
                Some(Watermark::FreeBytes(f)),
            ] => {
                if l < h {
                    Err(format!(
                        "low disk watermark [{low}] less than high disk watermark [{high}]"
                    ))
                } else if h < f {
                    Err(format!(
                        "high disk watermark [{high}] less than flood stage disk watermark [{flood_stage}]"
                    ))
                } else {
                    Ok(())
                }
            }
            _ => Err(format!(
                "unable to consistently parse [{LOW}={low}], [{HIGH}={high}], and [{FLOOD_STAGE}={flood_stage}] as \
                 percentage or bytes"
            )),
        }
    }

    /// How full `disk` is.
    #[must_use]
    pub fn level(&self, disk: &DiskUsage) -> Level {
        if self.flood_stage.exceeded_by(disk) {
            Level::FloodStage
        } else if self.high.exceeded_by(disk) {
            Level::High
        } else if self.low.exceeded_by(disk) {
            Level::Low
        } else {
            Level::Below
        }
    }

    /// The level of each node in `disks` among the live data nodes `data`: none when the watermarks are off, or when
    /// there is only one data node (OpenSearch's `enable_for_single_data_node` is false), as OpenSearch fails open.
    #[must_use]
    pub fn levels<'a>(
        &self,
        disks: &'a BTreeMap<String, DiskUsage>,
        data: usize,
    ) -> BTreeMap<&'a String, Level> {
        if !self.enabled || data <= 1 {
            return BTreeMap::new();
        }
        disks
            .iter()
            .map(|(node, disk)| (node, self.level(disk)))
            .collect()
    }
}

#[cfg(test)]
mod tests;

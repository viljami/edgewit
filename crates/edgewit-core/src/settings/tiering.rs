//! `index.tiering.state` (ADR 0517): where a remote-backed index is between the nodes with the `data` role, the hot ones,
//! and those with `warm`. Only `POST /{index}/_tier/*` and the cluster manager change it, as in OpenSearch.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::IndexSettings;

pub const STATE: &str = "index.tiering.state";

/// The replicas OpenSearch gives an index that it moves.
const REPLICAS: u32 = 1;

/// Where an index is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum State {
    #[default]
    Hot,
    HotToWarm,
    Warm,
    WarmToHot,
}

impl State {
    /// The state of an index on its way to the warm nodes, or to the hot ones.
    #[must_use]
    pub fn moving(to_warm: bool) -> Self {
        if to_warm {
            Self::HotToWarm
        } else {
            Self::WarmToHot
        }
    }

    /// The state at the end of the way, or `self` of an index that is not moving.
    #[must_use]
    pub fn target(self) -> Self {
        match self {
            Self::HotToWarm => Self::Warm,
            Self::WarmToHot => Self::Hot,
            still => still,
        }
    }

    /// The state at the start of the way, or `self` of an index that is not moving.
    #[must_use]
    pub fn source(self) -> Self {
        match self {
            Self::HotToWarm => Self::Hot,
            Self::WarmToHot => Self::Warm,
            still => still,
        }
    }

    #[must_use]
    pub fn is_moving(self) -> bool {
        self.target() != self
    }

    /// Its name in OpenSearch.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Hot => "HOT",
            Self::HotToWarm => "HOT_TO_WARM",
            Self::Warm => "WARM",
            Self::WarmToHot => "WARM_TO_HOT",
        }
    }
}

/// The tier of an index that was moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tiering {
    pub state: State,
    /// When its last move started, in milliseconds since the Unix epoch.
    pub started_ms: i64,
}

impl Tiering {
    /// Whether the index belongs on the warm nodes.
    #[must_use]
    pub fn is_warm(&self) -> bool {
        self.state.target() == State::Warm
    }
}

impl IndexSettings {
    /// Adds the settings OpenSearch shows of a moved index to its `settings`.
    pub(crate) fn render_tiering(&self, settings: &mut Value) {
        let Some(tiering) = &self.tiering else {
            return;
        };
        let (warm, store) = if tiering.is_warm() {
            ("true", "tiered-storage")
        } else {
            ("false", "default")
        };
        settings["tiering"] = json!({ "state": tiering.state.name() });
        settings["warm"] = warm.into();
        settings["composite_store"] = json!({ "type": store });
    }

    /// Where the index is: on the hot nodes until it is moved.
    #[must_use]
    pub fn tier(&self) -> State {
        self.tiering
            .map(|tiering| tiering.state)
            .unwrap_or_default()
    }

    /// Starts to move the index at `now_ms`. As in OpenSearch it then has one replica, unless the nodes say how many.
    pub fn start_moving(&mut self, to_warm: bool, now_ms: i64) {
        self.tiering = Some(Tiering {
            state: State::moving(to_warm),
            started_ms: now_ms,
        });
        if self.auto_expand_replicas.is_none() {
            self.number_of_replicas = REPLICAS;
        }
    }

    /// Ends the move of the index: every copy that has a node is on its tier.
    pub fn arrive(&mut self) {
        if let Some(tiering) = &mut self.tiering {
            tiering.state = tiering.state.target();
        }
    }

    /// Calls the move of the index off: it goes back to where it was.
    pub fn stop_moving(&mut self) {
        if let Some(tiering) = &mut self.tiering {
            tiering.state = tiering.state.source();
        }
    }
}

#[cfg(test)]
mod tests;

//! Two cluster settings of OpenSearch's security plugin that say how far document- and field-level security reach
//! (ADR 0514). They are the same on every node, and only the administrators of the security API change them.

use std::sync::atomic::{AtomicBool, Ordering};

/// Whether a role without a `dls`, `fls` or `masked_fields` on an index lifts those of the user's other roles.
pub const EMPTY_LIFTS: &str = "plugins.security.dfm_empty_overrides_all";

/// Whether a user who does not see all of an index may not write to it at all.
pub const WRITES_BLOCKED: &str = "plugins.security.dls.write_blocked";

/// Those that only an administrator of the security API may change.
pub const SENSITIVE: &[&str] = &[EMPTY_LIFTS, WRITES_BLOCKED];

static EMPTY: AtomicBool = AtomicBool::new(false);
static BLOCKED: AtomicBool = AtomicBool::new(false);

/// Sets both, each read with `is_on`.
pub fn set(is_on: impl Fn(&str) -> bool) {
    EMPTY.store(is_on(EMPTY_LIFTS), Ordering::Relaxed);
    BLOCKED.store(is_on(WRITES_BLOCKED), Ordering::Relaxed);
}

/// [`EMPTY_LIFTS`].
#[must_use]
pub fn empty_lifts() -> bool {
    EMPTY.load(Ordering::Relaxed)
}

/// [`WRITES_BLOCKED`].
#[must_use]
pub fn writes_blocked() -> bool {
    BLOCKED.load(Ordering::Relaxed)
}

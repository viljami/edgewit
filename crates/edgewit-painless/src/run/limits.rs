//! Counts what a script takes, and stops it when that is too much.

use super::Run;
use crate::fault::{Fault, thrown};

/// After how many steps a script looks whether it should stop.
const PAUSE: usize = 100;

impl Run<'_> {
    /// Counts `bytes` that are written somewhere.
    ///
    /// # Errors
    ///
    /// More of them than a script may take.
    pub fn grow(&mut self, bytes: usize) -> Result<(), Fault> {
        self.fits(bytes)?;
        self.bytes += bytes;
        Ok(())
    }

    /// Whether the script may take `bytes` more, which are not counted yet.
    pub(crate) fn fits(&self, bytes: usize) -> Result<(), Fault> {
        if self.bytes.saturating_add(bytes) > self.limits.bytes {
            let limit = self.limits.bytes;
            let why =
                format!("[script] Data too large, the script takes more than [{limit}] bytes");
            return Err(thrown("CircuitBreakingException", why));
        }
        Ok(())
    }

    /// Counts a step, and looks now and then whether the script has to stop.
    ///
    /// # Errors
    ///
    /// Whatever stops it.
    pub fn step(&mut self) -> Result<(), Fault> {
        self.steps += 1;
        if self.steps.is_multiple_of(PAUSE) {
            (self.limits.stop)()?;
        }
        Ok(())
    }
}

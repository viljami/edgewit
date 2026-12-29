//! Reading the times of rows for the algorithms that learn from them (ADR 0484).

use edgewit_learn::{Fault, algorithm::Parameters, frame::Frame};

use crate::{
    aggs::zone::Zone,
    date_format::{self, Fill},
    java_time::Parsed,
};

/// Turns the times that `frame` has as texts into milliseconds since 1970, for an algorithm that asks for them.
///
/// # Errors
///
/// The time zone is not known, or a text does not have the format.
pub fn dated(frame: &mut Frame, parameters: &Parameters) -> Result<(), Fault> {
    let Some(times) = parameters.times() else {
        return Ok(());
    };
    let zone = Zone::parse(&times.zone)
        .ok_or_else(|| Fault::argument(format!("Unknown time zone [{}]", times.zone)))?;
    times.read(frame, |text| {
        let time = date_format::read(&times.format, text, Fill::Start)?;
        Some(match time {
            Parsed::Local(local) => zone.to_utc(local),
            known => known.utc(),
        })
    })
}

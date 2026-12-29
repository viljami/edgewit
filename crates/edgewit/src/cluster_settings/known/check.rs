//! Whether a setting takes a value.

use edgewit_cluster::state::{balancing::Allow, disk::Watermark};
use edgewit_core::{
    aggs::render::java_double, java_number, java_regex::JavaRegex, setting, settings::slow_logs,
    units,
};
use edgewit_security::teams::Sharing;

use super::Kind;
use crate::{
    auto_create,
    error::OpenSearchError,
    insights::settings as insights,
    limits::breakers,
    workload::{pressure::settings as pressure, settings as workload},
};

/// Refuses a value its setting does not take, with OpenSearch's wording.
pub(in crate::cluster_settings) fn check(
    name: &str,
    kind: Kind,
    text: &str,
) -> Result<(), OpenSearchError> {
    let refused = |reason: String| Err(OpenSearchError::illegal_argument(reason));
    match kind {
        Kind::Off if text == "true" => refused(format!(
            "[{name}] cannot be true: Edgewit does not limit who may use a connector or a model"
        )),
        Kind::Bool | Kind::Off => Ok(setting::boolean(text).map(|_| ())?),
        Kind::Int(min) => Ok(setting::whole(name, text, min, i32::MAX).map(|_| ())?),
        Kind::Level => Ok(slow_logs::check_level(text)?),
        Kind::AtLeast(min) => Ok(setting::whole(name, text, min, i64::MAX).map(|_| ())?),
        Kind::Between(min, max) => Ok(setting::whole(name, text, min, max).map(|_| ())?),
        Kind::Double(min) => check_double(name, text, (min, f64::MAX)),
        Kind::Share => check_double(name, text, (0.0, 1.0)),
        // OpenSearch names the setting without `cluster.routing.` and the value in upper case.
        Kind::OneOf(words) if !words.contains(&text.to_ascii_lowercase().as_str()) => {
            refused(format!(
                "Illegal {} value [{}]",
                name.trim_start_matches("cluster.routing."),
                text.to_ascii_uppercase()
            ))
        }
        Kind::Sharing if Sharing::read(text).is_none() => refused(format!(
            "Setting value must be one of [[{}]]",
            Sharing::NAMES.join(", ")
        )),
        Kind::Exactly(words) if !words.contains(&text) => refused(format!(
            "Failed to parse value [{text}] for setting [{name}], must be one of [{}]",
            words.join(", ")
        )),
        // OpenSearch shows the setting as it describes itself.
        Kind::Allow if Allow::read(text).is_none() => {
            let setting = [
                "{".to_owned(),
                format!("  \"key\" : \"{name}\","),
                "  \"properties\" : [\n    \"Dynamic\",\n    \"NodeScope\"\n  ],".to_owned(),
                "  \"is_group_setting\" : false,".to_owned(),
                format!("  \"default\" : \"{}\"\n}}", Allow::default().name()),
            ];
            refused(format!("Illegal value for {}: {text}", setting.join("\n")))
        }
        Kind::Memory => breakers::check(name, text).or_else(refused),
        Kind::Watermark if Watermark::parse(text).is_none() => refused(format!(
            "failed to parse setting [{name}] with value [{text}] as a size in bytes: unit is missing or unrecognized"
        )),
        Kind::Expression => Ok(JavaRegex::whole(text).map(|_| ())?),
        Kind::Time => Ok(units::time_value(name, text).map(|_| ())?),
        Kind::Length if units::time_value(name, text)?.is_none() => refused(format!(
            "failed to parse value [{text}] for setting [{name}], must be >= [0ms]"
        )),
        Kind::Size => Ok(units::byte_size(name, text).map(|_| ())?),
        Kind::Within(least, most) => {
            let millis = units::time_value(name, text)?.map_or(0, |time| time.as_millis());
            let limit = if millis < u128::from(least) {
                format!(">= [{}]", shown(least))
            } else if millis > u128::from(most) {
                format!("<= [{most}ms]")
            } else {
                return Ok(());
            };
            refused(format!(
                "failed to parse value [{text}] for setting [{name}], must be {limit}"
            ))
        }
        Kind::Window => insights::check_window(name, text),
        Kind::Choice(choice) => insights::check_choice(choice, text),
        Kind::Idle => insights::check_idle(name, text),
        Kind::WorkloadMode => workload::check_mode(text),
        Kind::Mode(modes) => pressure::check_mode(modes, text),
        Kind::Threshold(most) => workload::check_threshold(name, double(name, text)?, most),
        Kind::AboveZero(most) => pressure::check_above_zero(name, double(name, text)?, most),
        Kind::AutoCreate => auto_create::check(text).or_else(refused),
        _ => Ok(()),
    }
}

/// The number that `text` is.
/// The least time of a setting as OpenSearch writes it: `10s`, `50ms`.
pub fn shown(millis: u64) -> String {
    units::time_text(i64::try_from(millis).unwrap_or(i64::MAX))
}

fn double(name: &str, text: &str) -> Result<f64, OpenSearchError> {
    java_number::parse_double(text).ok_or_else(|| setting::unreadable(name, text).into())
}

/// Refuses a number under or over its limits.
fn check_double(name: &str, text: &str, (min, max): (f64, f64)) -> Result<(), OpenSearchError> {
    let number = double(name, text)?;
    let limit = if number < min {
        format!(">= {min:?}")
    } else if number > max {
        format!("<= {}", java_double(max))
    } else {
        return Ok(());
    };
    let reason = format!("Failed to parse value [{text}] for setting [{name}] must be {limit}");
    Err(OpenSearchError::illegal_argument(reason))
}

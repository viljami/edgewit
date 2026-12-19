//! Date math in index names, as `date_index_name` writes them and OpenSearch resolves them on a write:
//! `<logs-{2026-12-19||/M{yyyy-MM|UTC}}>` names `logs-2026-12`. Each `{...}` holds a date (`now` or a date in its
//! format followed by `||`), date math, and `{format|time zone}`, by default `{uuuu.MM.dd|UTC}`; `\` escapes a
//! character.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/#date-math-support-for-index-names>

use super::java_time::{Parsed, Pattern};
use crate::{aggs::zone::Zone, date_math, error::IndexError};

const DEFAULT_FORMAT: &str = "uuuu.MM.dd";

/// `name` with its date math resolved at `now` (epoch milliseconds); a name without `<...>` is returned as it is.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for an expression that does not resolve.
pub fn resolve(name: &str, now: i64) -> Result<String, IndexError> {
    let Some(inner) = name
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
    else {
        return Ok(name.to_owned());
    };
    let invalid = || IndexError::parse(format!("invalid dynamic name expression [{inner}]"));
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push(chars.next().ok_or_else(invalid)?),
            '{' => {
                let mut expression = String::new();
                let mut depth = 0;
                loop {
                    match chars.next().ok_or_else(invalid)? {
                        '\\' => expression.push(chars.next().ok_or_else(invalid)?),
                        '{' => {
                            depth += 1;
                            expression.push('{');
                        }
                        '}' if depth == 0 => break,
                        '}' => {
                            depth -= 1;
                            expression.push('}');
                        }
                        other => expression.push(other),
                    }
                }
                out.push_str(&evaluate(&expression, now).ok_or_else(invalid)?);
            }
            '}' => return Err(invalid()),
            other => out.push(other),
        }
    }
    Ok(out)
}

/// One `{...}`: `date||math{format|zone}`.
fn evaluate(expression: &str, now: i64) -> Option<String> {
    let (math, settings) = match expression.split_once('{') {
        Some((math, rest)) => (math, rest.strip_suffix('}')?),
        None => (expression, ""),
    };
    let (format, zone) = match settings.split_once('|') {
        Some((format, zone)) => (format, Zone::parse(zone)?),
        None => (settings, Zone::UTC),
    };
    let pattern = Pattern::new(if format.is_empty() {
        DEFAULT_FORMAT
    } else {
        format
    })?;
    let (anchor, operations) = if let Some(operations) = math.strip_prefix("now") {
        (now, operations)
    } else {
        let (date, operations) = math.split_once("||").unwrap_or((math, ""));
        let anchor = match pattern.parse(date)? {
            Parsed::Instant(millis) | Parsed::Offset(millis, _) => millis,
            Parsed::Local(local) => zone.to_utc(local),
        };
        (anchor, operations)
    };
    let local = date_math::apply(anchor + zone.offset_at(anchor), operations, false)?;
    let instant = zone.to_utc(local);
    Some(pattern.format(instant, zone.offset_at(instant)))
}

#[cfg(test)]
mod tests;

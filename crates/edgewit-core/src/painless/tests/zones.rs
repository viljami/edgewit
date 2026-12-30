//! Scripts about time zones and patterns with the answers of OpenSearch 3.10.1's `_scripts/painless/_execute`, in
//! `zones.txt`: a script, and after `=>` what it gave as a text, or its error.

use edgewit_painless::value::show;

use super::{For, caused_by, compile, fixed, run};
use crate::error::IndexError;

/// What `script` gives, as a text.
fn shown(script: &str) -> Result<String, IndexError> {
    let ready = compile(For::Test, script)?;
    Ok(show(&run(&ready, script, vec![fixed("{}")?])?))
}

/// The kind and the reason of what a script threw.
fn thrown(error: &IndexError) -> String {
    let cause = caused_by(error).unwrap();
    let reason = &cause.reason;
    let reason = if reason.is_empty() {
        String::new()
    } else {
        format!(": {reason}")
    };
    format!("{}{reason}", cause.kind.as_str())
}

#[test]
fn zones_and_patterns_answer_as_in_opensearch() {
    let recorded: Vec<&str> = include_str!("zones.txt").lines().collect();
    let mut wrong = Vec::new();
    for pair in recorded.chunks(2) {
        let expected = pair[1].strip_prefix("=>").unwrap().trim_start_matches(' ');
        let (answer, expected) = match shown(pair[0]) {
            Ok(text) => (text, expected),
            Err(error) => (
                thrown(&error),
                expected.split_once(", ").map_or(expected, |(_, why)| why),
            ),
        };
        if answer != expected {
            wrong.push(format!("{}\n=> {expected}\nbut {answer}", pair[0]));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Java writes the names that a zone has at the time, as `EET`; Edgewit knows only its distance from UTC.
#[test]
fn a_zone_is_written_as_its_offset() {
    let script = "ZonedDateTime.parse('2024-02-29T12:34:56Z').format(DateTimeFormatter.ofPattern('HH:mm z').withZone(ZoneId.of('Europe/Helsinki')))";
    assert_eq!(shown(script).unwrap(), "14:34 GMT+02:00");
}

//! What an administrator wants to know of a certificate: who issued it to whom, and until when it is valid.

use serde::Serialize;

use super::{Alternative, alternatives, from_subject, part, text};
use crate::der::{CONTEXT_0, Reader, SEQUENCE, SET};

/// The tag of a date with a year of two digits, `UTCTime`.
const SHORT_YEAR: u8 = 0x17;

/// A certificate as the security plugin describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Details {
    pub issuer_dn: String,
    pub subject_dn: String,
    /// The subject alternative names as Java writes a list of them: `[[2, localhost], [7, 127.0.0.1]]`.
    pub san: String,
    /// In decimal digits.
    pub serial_number: String,
    pub not_before: String,
    pub not_after: String,
}

impl Details {
    /// The details of the certificate `der`; `None` if it cannot be read.
    #[must_use]
    pub fn new(der: &[u8]) -> Option<Self> {
        let mut certificate = Reader(Reader(der).value(SEQUENCE)?);
        let mut content = Reader(certificate.value(SEQUENCE)?);
        let _version = content.value(CONTEXT_0);
        let serial_number = decimal(content.unsigned()?);
        let _algorithm = content.value(SEQUENCE)?;
        let issuer_dn = name(content.value(SEQUENCE)?)?;
        let mut validity = Reader(content.value(SEQUENCE)?);
        let mut date = || validity.any().and_then(|(tag, value)| date(tag, value));
        let (not_before, not_after) = (date()?, date()?);
        let subject_dn = name(content.value(SEQUENCE)?)?;
        Some(Self {
            issuer_dn,
            subject_dn,
            san: listed(&alternatives(content).unwrap_or_default()),
            serial_number,
            not_before,
            not_after,
        })
    }
}

/// The subject of the certificate `der`.
pub(super) fn subject(der: &[u8]) -> Option<String> {
    name(from_subject(der)?.value(SEQUENCE)?)
}

/// The name with these `parts`, the most specific first; empty for one without any.
fn name(parts: &[u8]) -> Option<String> {
    let mut parts = Reader(parts);
    let mut texts = Vec::new();
    while !parts.0.is_empty() {
        texts.insert(0, text(&part(parts.value(SET)?)?));
    }
    Some(texts.join(","))
}

fn listed(names: &[(Alternative, String)]) -> String {
    let names: Vec<String> = names
        .iter()
        .map(|(kind, name)| {
            // RFC 5280 §4.2.1.6: the tags of a GeneralName.
            let kind = match kind {
                Alternative::Email => 1,
                Alternative::Dns => 2,
                Alternative::Uri => 6,
                Alternative::Ip => 7,
            };
            format!("[{kind}, {name}]")
        })
        .collect();
    if names.is_empty() {
        String::new()
    } else {
        format!("[{}]", names.join(", "))
    }
}

/// The digits of the number with these `bytes`, the highest first.
fn decimal(bytes: &[u8]) -> String {
    // The lowest digit first.
    let mut digits = vec![0_u16];
    for byte in bytes {
        let mut carry = u16::from(*byte);
        for digit in &mut digits {
            carry += *digit * 256;
            *digit = carry % 10;
            carry /= 10;
        }
        while carry > 0 {
            digits.push(carry % 10);
            carry /= 10;
        }
    }
    digits.iter().rev().map(u16::to_string).collect()
}

/// The date `value` with the tag `tag` in ISO 8601. RFC 5280 §4.1.2.5: in UTC, with seconds.
fn date(tag: u8, value: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(value).ok()?.strip_suffix('Z')?;
    let text = match text.get(..2) {
        Some(year) if tag == SHORT_YEAR => {
            let century = if year < "50" { "20" } else { "19" };
            format!("{century}{text}")
        }
        _ => text.to_owned(),
    };
    if text.len() != 14 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let part = |from: usize| &text[from..from + 2];
    let [month, day, hour, minute, second] = [4, 6, 8, 10, 12].map(part);
    Some(format!(
        "{}-{month}-{day}T{hour}:{minute}:{second}Z",
        &text[..4]
    ))
}

#[cfg(test)]
mod tests;

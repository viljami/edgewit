//! What a client certificate (RFC 5280) says about its owner, with the names written as OpenSearch writes them. The
//! signature is checked before, by the TLS handshake.

mod details;

use std::{
    fmt::Write as _,
    net::{Ipv4Addr, Ipv6Addr},
};

pub use self::details::Details;
use crate::der::{CONTEXT_0, INTEGER, OBJECT_ID, OCTET_STRING, Reader, SEQUENCE, SET};

/// The extensions of a certificate, `[3]`.
const EXTENSIONS: u8 = 0xa3;
/// The object id 2.5.29.17 in DER.
const SUBJECT_ALTERNATIVE_NAME: &[u8] = &[0x55, 0x1d, 0x11];
/// The first part of the object ids of X.500 attributes, 2.5.4, in DER.
const X500: &[u8] = &[0x55, 0x04];

/// The kinds of subject alternative names that can name a user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alternative {
    Email,
    Dns,
    Uri,
    Ip,
}

/// The certificate that a client showed.
#[derive(Debug, Clone)]
pub struct Certificate {
    /// The whole subject, the most specific part first: `CN=ann,OU=dev,O=Example`.
    pub principal: String,
    /// How many certificates the client sent.
    pub chain: usize,
    /// The whole subject of each of them.
    pub subjects: Vec<String>,
    /// The type and the value of each part of the subject, in the same order. Of a part with several, the first.
    parts: Vec<(String, String)>,
    alternatives: Vec<(Alternative, String)>,
}

impl Certificate {
    /// The first certificate of the `chain` that a client sent. `None` if that cannot be read or has no subject.
    #[must_use]
    pub fn new(chain: &[impl AsRef<[u8]>]) -> Option<Self> {
        let mut content = from_subject(chain.first()?.as_ref())?;
        let mut subject = Reader(content.value(SEQUENCE)?);
        let mut parts = Vec::new();
        while !subject.0.is_empty() {
            parts.insert(0, part(subject.value(SET)?)?);
        }
        let texts: Vec<String> = parts.iter().map(|part| text(part)).collect();
        let first = |part: Vec<Attribute>| {
            let first = part.into_iter().next();
            first.map(|attribute| (attribute.kind, attribute.value))
        };
        (!parts.is_empty()).then(|| Self {
            principal: texts.join(","),
            chain: chain.len(),
            subjects: chain
                .iter()
                .filter_map(|certificate| details::subject(certificate.as_ref()))
                .collect(),
            parts: parts.into_iter().filter_map(first).collect(),
            alternatives: alternatives(content).unwrap_or_default(),
        })
    }

    /// The values of the type `kind` in the subject, the most specific first.
    pub fn subject(&self, kind: &str) -> impl Iterator<Item = &str> {
        let parts = self.parts.iter();
        parts
            .filter(move |(found, _)| found.eq_ignore_ascii_case(kind))
            .map(|(_, value)| value.as_str())
    }

    /// The subject alternative names of the kind `kind`.
    pub fn alternatives(&self, kind: Alternative) -> impl Iterator<Item = &str> {
        let names = self.alternatives.iter();
        names
            .filter(move |(found, _)| *found == kind)
            .map(|(_, name)| name.as_str())
    }
}

/// The content of the certificate `der` from its subject on.
pub(crate) fn from_subject(der: &[u8]) -> Option<Reader<'_>> {
    // RFC 5280 §4.1: the version, which only version 1 leaves out, then the serial number, the signature algorithm, the
    // issuer and the validity come before the subject.
    let mut certificate = Reader(Reader(der).value(SEQUENCE)?);
    let mut content = Reader(certificate.value(SEQUENCE)?);
    let _version = content.value(CONTEXT_0);
    content.value(INTEGER)?;
    for _ in 0..3 {
        content.value(SEQUENCE)?;
    }
    Some(content)
}

struct Attribute {
    kind: String,
    value: String,
    /// Whether the value is text, and not the bytes of something else in hexadecimal.
    is_text: bool,
}

/// The attributes of one part of a name, in the order in which Java sorts them.
fn part(set: &[u8]) -> Option<Vec<Attribute>> {
    let mut set = Reader(set);
    let mut attributes = Vec::new();
    while !set.0.is_empty() {
        let mut attribute = Reader(set.value(SEQUENCE)?);
        let kind = kind(attribute.value(OBJECT_ID)?)?;
        let bytes = attribute.0;
        let (tag, value) = attribute.any()?;
        let decoded = decode(tag, value);
        attributes.push(Attribute {
            kind,
            is_text: decoded.is_some(),
            value: decoded.unwrap_or_else(|| hexadecimal(bytes)),
        });
    }
    attributes.sort_by_cached_key(|attribute| {
        let value = attribute.value.to_lowercase();
        (attribute.kind.clone(), value)
    });
    (!attributes.is_empty()).then_some(attributes)
}

/// The name of the attribute type with the object id `id`.
fn kind(id: &[u8]) -> Option<String> {
    let known = match id.strip_prefix(X500) {
        Some([3]) => "CN",
        Some([4]) => "SURNAME",
        Some([5]) => "SERIALNUMBER",
        Some([6]) => "C",
        Some([7]) => "L",
        Some([8]) => "ST",
        Some([9]) => "STREET",
        Some([10]) => "O",
        Some([11]) => "OU",
        Some([12]) => "T",
        Some([42]) => "GIVENNAME",
        Some([43]) => "INITIALS",
        Some([44]) => "GENERATION",
        Some([46]) => "DNQ",
        _ => match id {
            // 0.9.2342.19200300.100.1.1 and .25, and 1.2.840.113549.1.9.1
            [9, 146, 38, 137, 147, 242, 44, 100, 1, 1] => "UID",
            [9, 146, 38, 137, 147, 242, 44, 100, 1, 25] => "DC",
            [42, 134, 72, 134, 247, 13, 1, 9, 1] => "EMAILADDRESS",
            _ => return numbers(id).map(|numbers| format!("OID.{numbers}")),
        },
    };
    Some(known.to_owned())
}

/// The object id `id` in numbers with dots between them.
fn numbers(id: &[u8]) -> Option<String> {
    let mut numbers: Vec<u64> = Vec::new();
    let mut number: u64 = 0;
    for byte in id {
        number = number.checked_mul(128)? + u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            // The first number holds two.
            if numbers.is_empty() {
                let first = (number / 40).min(2);
                numbers.push(first);
                number -= first * 40;
            }
            numbers.push(number);
            number = 0;
        }
    }
    let numbers: Vec<String> = numbers.iter().map(u64::to_string).collect();
    Some(numbers.join("."))
}

/// The text of a value, without the spaces at its end; `None` for a value that is no text.
fn decode(tag: u8, value: &[u8]) -> Option<String> {
    let text = match tag {
        // UTF8String, PrintableString, IA5String and GeneralString.
        0x0c | 0x13 | 0x16 | 0x1b => String::from_utf8(value.to_vec()).ok()?,
        // TeletexString, which everybody takes for Latin-1.
        0x14 => value.iter().copied().map(char::from).collect(),
        // UniversalString
        0x1c => {
            let (characters, rest) = value.as_chunks();
            let characters = characters.iter().map(|bytes| u32::from_be_bytes(*bytes));
            let text: Option<String> = characters.map(char::from_u32).collect();
            text.filter(|_| rest.is_empty())?
        }
        // BMPString
        0x1e => {
            let (units, rest) = value.as_chunks();
            let units: Vec<u16> = units.iter().copied().map(u16::from_be_bytes).collect();
            let text = String::from_utf16(&units).ok();
            text.filter(|_| rest.is_empty())?
        }
        _ => return None,
    };
    let trimmed = text.trim_end_matches(' ');
    // A value of nothing but spaces keeps one.
    let is_blank = trimmed.is_empty() && !text.is_empty();
    Some(if is_blank { " " } else { trimmed }.to_owned())
}

fn hexadecimal(bytes: &[u8]) -> String {
    bytes.iter().fold("#".to_owned(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The part `attributes` of a name as text, with a backslash before what has a meaning in a name (RFC 2253).
fn text(attributes: &[Attribute]) -> String {
    let texts: Vec<String> = attributes
        .iter()
        .map(|attribute| {
            let mut text = format!("{}=", attribute.kind);
            let mut is_start = true;
            for character in attribute.value.chars() {
                is_start &= character == ' ';
                if attribute.is_text && (is_start || ",=+<>#;\"\\".contains(character)) {
                    text.push('\\');
                }
                text.push(character);
            }
            text
        })
        .collect();
    texts.join("+")
}

/// The subject alternative names in `content`, that of a certificate after its subject.
fn alternatives(mut content: Reader<'_>) -> Option<Vec<(Alternative, String)>> {
    let mut extensions = loop {
        let (tag, value) = content.any()?;
        if tag == EXTENSIONS {
            break Reader(Reader(value).value(SEQUENCE)?);
        }
    };
    let mut names = loop {
        let mut extension = Reader(extensions.value(SEQUENCE)?);
        if extension.value(OBJECT_ID)? == SUBJECT_ALTERNATIVE_NAME {
            // What is there before the value says whether the extension is critical.
            while extension.0.first() != Some(&OCTET_STRING) {
                extension.any()?;
            }
            break Reader(Reader(extension.value(OCTET_STRING)?).value(SEQUENCE)?);
        }
    };
    let mut alternatives = Vec::new();
    while let Some((tag, value)) = names.any() {
        let text = || String::from_utf8(value.to_vec()).ok();
        let found = match tag {
            0x81 => (Alternative::Email, text()),
            0x82 => (Alternative::Dns, text()),
            0x86 => (Alternative::Uri, text()),
            0x87 => (Alternative::Ip, address(value)),
            _ => continue,
        };
        if let (kind, Some(name)) = found {
            alternatives.push((kind, name));
        }
    }
    Some(alternatives)
}

/// An IP address as Java writes it: an IPv6 address with all of its groups.
fn address(bytes: &[u8]) -> Option<String> {
    if let Ok(bytes) = <[u8; 4]>::try_from(bytes) {
        return Some(Ipv4Addr::from(bytes).to_string());
    }
    let address = Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?);
    let groups = address.segments().map(|group| format!("{group:x}"));
    let mapped = address.to_ipv4_mapped().map(|address| address.to_string());
    Some(mapped.unwrap_or_else(|| groups.join(":")))
}

#[cfg(test)]
mod tests;

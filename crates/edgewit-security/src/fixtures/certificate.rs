//! Certificates in DER as a test wants them, with no key and no signature.

use crate::certificate::Certificate;

pub const UTF8: u8 = 0x0c;
pub const COMMON_NAME: &[u8] = &[0x55, 0x04, 3];
pub const UNIT: &[u8] = &[0x55, 0x04, 11];
pub const ORGANIZATION: &[u8] = &[0x55, 0x04, 10];

/// An attribute: its type, and the tag and the bytes of its value.
pub type Attribute<'a> = (&'a [u8], u8, &'a [u8]);

/// The value `content` with the tag `tag`.
pub fn value(tag: u8, content: &[u8]) -> Vec<u8> {
    let length = u16::try_from(content.len()).expect("a short value");
    let [high, low] = length.to_be_bytes();
    [&[tag, 0x82, high, low], content].concat()
}

/// The certificate of the owner that `parts` name, the least specific first, with the alternative names `names`.
pub fn der(parts: &[&[Attribute]], names: &[(u8, &[u8])]) -> Vec<u8> {
    let attribute = |(kind, tag, text): &Attribute| {
        value(0x30, &[value(0x06, kind), value(*tag, text)].concat())
    };
    let part = |part: &&[Attribute]| {
        let attributes: Vec<u8> = part.iter().flat_map(attribute).collect();
        value(0x31, &attributes)
    };
    let subject: Vec<u8> = parts.iter().flat_map(part).collect();
    let names: Vec<u8> = names
        .iter()
        .flat_map(|(tag, name)| value(*tag, name))
        .collect();
    let extension = |id: &[u8], rest: &[u8], content: Vec<u8>| {
        let content = [&value(0x06, id), rest, &value(0x04, &content)].concat();
        value(0x30, &content)
    };
    let extensions = [
        extension(&[0x55, 0x1d, 0x0f], &[], value(0x30, &[])),
        extension(&[0x55, 0x1d, 0x11], &[1, 1, 0xff], value(0x30, &names)),
    ]
    .concat();
    let nothing = value(0x30, &[]);
    let content = [
        value(0xa0, &[2, 1, 2]),
        value(0x02, &[1]),
        nothing.repeat(3),
        value(0x30, &subject),
        nothing.clone(),
        value(0xa3, &value(0x30, &extensions)),
    ]
    .concat();
    value(0x30, &[value(0x30, &content), nothing].concat())
}

/// The certificate of the user `name` in the units `ops` and then `dev`, with the alternative names `names`.
pub fn of(name: &str, names: &[(u8, &[u8])]) -> Certificate {
    let parts: &[&[Attribute]] = &[
        &[(ORGANIZATION, UTF8, b"Example")],
        &[(UNIT, UTF8, b"ops")],
        &[(UNIT, UTF8, b"dev")],
        &[(COMMON_NAME, UTF8, name.as_bytes())],
    ];
    Certificate::new(&[der(parts, names)]).expect("a certificate")
}

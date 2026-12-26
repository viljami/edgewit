//! The messages by which a client shows who it is (RFC 4120, RFC 4121 and RFC 4178), as far as a service reads them.

use super::{Name, crypto::Key};
use crate::der::{INTEGER, OBJECT_ID, OCTET_STRING, Reader, SEQUENCE};

/// What GSS-API puts around the first token of a mechanism.
const TOKEN: u8 = 0x60;
/// The object id of SPNEGO, 1.3.6.1.5.5.2.
const SPNEGO: &[u8] = &[0x2b, 6, 1, 5, 5, 2];
/// The object ids of Kerberos, 1.2.840.113554.1.2.2, and as old Windows writes it, 1.2.840.48018.1.2.2.
const KERBEROS: [&[u8]; 2] = [
    &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x12, 1, 2, 2],
    &[0x2a, 0x86, 0x48, 0x82, 0xf7, 0x12, 1, 2, 2],
];
/// The number in front of an AP-REQ (RFC 4121 §4.1).
const REQUEST: &[u8] = &[1, 0];

const GENERAL_STRING: u8 = 0x1b;
const BIT_STRING: u8 = 0x03;
const TIME: u8 = 0x18;

/// The members of a sequence, each with the number of its tag.
struct Members<'a>(Vec<(u8, &'a [u8])>);

impl<'a> Members<'a> {
    /// The members of the sequence `bytes`, which is inside the tag `outer`.
    fn new(outer: u8, bytes: &'a [u8]) -> Option<Self> {
        Self::of(&mut Reader(Reader(bytes).value(outer)?))
    }

    /// The members of the next sequence of `reader`.
    fn of(reader: &mut Reader<'a>) -> Option<Self> {
        let mut content = Reader(reader.value(SEQUENCE)?);
        let mut members = Vec::new();
        while !content.0.is_empty() {
            members.push(content.any()?);
        }
        Some(Self(members))
    }

    /// The member with the number `number`.
    fn get(&self, number: u8) -> Option<Reader<'a>> {
        let mut members = self.0.iter();
        let found = members.find(|(tag, _)| *tag == 0xa0 | number);
        found.map(|(_, content)| Reader(content))
    }

    fn number(&self, number: u8) -> Option<i64> {
        integer(self.get(number)?.value(INTEGER)?)
    }

    fn time(&self, number: u8) -> Option<i64> {
        seconds(self.get(number)?.value(TIME)?)
    }

    /// Whether the flag `at` of the member `number` is set.
    fn flag(&self, number: u8, at: usize) -> Option<bool> {
        // The first byte counts the bits at the end that do not count.
        let (_, flags) = self.get(number)?.value(BIT_STRING)?.split_first()?;
        Some(flags.get(at / 8)? >> (7 - at % 8) & 1 == 1)
    }

    /// The name whose realm is the member `realm`, and whose parts are the next one.
    fn name(&self, realm: u8) -> Option<Name> {
        let parts = Self::of(&mut self.get(realm + 1)?)?;
        let mut parts = Reader(parts.get(1)?.value(SEQUENCE)?);
        let mut name = Name {
            realm: text(self.get(realm)?.value(GENERAL_STRING)?)?,
            parts: Vec::new(),
        };
        while !parts.0.is_empty() {
            name.parts.push(text(parts.value(GENERAL_STRING)?)?);
        }
        (!name.parts.is_empty()).then_some(name)
    }
}

/// Something encrypted.
pub struct Encrypted<'a> {
    /// The number of the encryption type.
    pub kind: i64,
    /// The version of the key.
    pub version: Option<i64>,
    pub bytes: &'a [u8],
}

impl<'a> Encrypted<'a> {
    fn new(mut member: Reader<'a>) -> Option<Self> {
        let members = Members::of(&mut member)?;
        Some(Self {
            kind: members.number(0)?,
            version: members.number(1),
            bytes: members.get(2)?.value(OCTET_STRING)?,
        })
    }
}

/// An AP-REQ: a ticket for a service, and what shows that its owner sent it.
pub struct Request<'a> {
    pub service: Name,
    pub ticket: Encrypted<'a>,
    pub authenticator: Encrypted<'a>,
}

impl<'a> Request<'a> {
    /// The request in the token `token`, inside SPNEGO or not. `None` for one that cannot be read, or that starts with
    /// another mechanism, such as NTLM.
    pub fn new(token: &'a [u8]) -> Option<Self> {
        let mut content = Reader(Reader(token).value(TOKEN)?);
        let mut mechanism = content.value(OBJECT_ID)?;
        if mechanism == SPNEGO {
            let offer = Members::of(&mut Reader(content.value(0xa0)?))?;
            let token = offer.get(2)?.value(OCTET_STRING)?;
            content = Reader(Reader(token).value(TOKEN)?);
            mechanism = content.value(OBJECT_ID)?;
        }
        if !KERBEROS.contains(&mechanism) {
            return None;
        }
        let members = Members::new(0x6e, content.0.strip_prefix(REQUEST)?)?;
        // A ticket in the key of a session of the service itself is not for one with a keytab.
        let is_plain =
            members.number(0)? == 5 && members.number(1)? == 14 && !members.flag(2, 1)?;
        let ticket = Members::new(0x61, members.get(3)?.0)?;
        (is_plain && ticket.number(0)? == 5).then_some(())?;
        Some(Self {
            service: ticket.name(1)?,
            ticket: Encrypted::new(ticket.get(3)?)?,
            authenticator: Encrypted::new(members.get(4)?)?,
        })
    }
}

/// What the Kerberos server says in a ticket.
pub struct Ticket {
    pub client: Name,
    /// The key that only the client and the service have.
    pub session: Key,
    /// From when to when the ticket is good, in seconds since 1970.
    pub start: i64,
    pub end: i64,
    /// Whether it is good only once the server has renewed it.
    pub is_invalid: bool,
    /// Whether the realms between that of the client and this one were checked, or there are none.
    pub is_trusted: bool,
}

impl Ticket {
    /// The decrypted part of a ticket.
    pub fn new(text: &[u8]) -> Option<Self> {
        let members = Members::new(0x63, text)?;
        let key = Members::of(&mut members.get(1)?)?;
        let between = Members::of(&mut members.get(4)?)?;
        Some(Self {
            client: members.name(2)?,
            session: Key::new(key.number(0)?, key.get(1)?.value(OCTET_STRING)?)?,
            start: match members.get(6) {
                Some(_) => members.time(6)?,
                None => members.time(5)?,
            },
            end: members.time(7)?,
            is_invalid: members.flag(0, 7)?,
            is_trusted: members.flag(0, 12)? || between.get(1)?.value(OCTET_STRING)?.is_empty(),
        })
    }
}

/// What shows that the owner of the ticket sent it, and when.
pub struct Authenticator {
    pub client: Name,
    pub time: i64,
}

impl Authenticator {
    /// The decrypted authenticator of a request, which must be one of GSS-API (RFC 4121 §4.1.1).
    pub fn new(text: &[u8]) -> Option<Self> {
        let members = Members::new(0x62, text)?;
        let checksum = Members::of(&mut members.get(3)?)?;
        let is_gss = members.number(0)? == 5 && checksum.number(0)? == 0x8003;
        is_gss.then_some(Self {
            client: members.name(1)?,
            time: members.time(5)?,
        })
    }
}

fn text(bytes: &[u8]) -> Option<String> {
    String::from_utf8(bytes.to_vec()).ok()
}

/// An integer of up to 8 bytes.
fn integer(bytes: &[u8]) -> Option<i64> {
    let sign = if bytes.first()? & 0x80 == 0 { 0 } else { -1 };
    (bytes.len() <= 8).then(|| {
        bytes
            .iter()
            .fold(sign, |value, byte| value << 8 | i64::from(*byte))
    })
}

/// The seconds from 1970 to `time`, such as `20261226080208Z`.
fn seconds(time: &[u8]) -> Option<i64> {
    let digits = time
        .strip_suffix(b"Z")
        .filter(|digits| digits.len() == 14)?;
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let number = |from: usize, to: usize| {
        let digits = digits[from..to].iter();
        digits.fold(0, |number, digit| number * 10 + i64::from(digit - b'0'))
    };
    let (year, month, day) = (number(0, 4), number(4, 6), number(6, 8));
    if !(1970..).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Years that start in March, so that a leap day is the last one.
    let (year, month) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + day - 1;
    // From March 1 of the year 0 to 1970.
    let days = days - 719_468;
    Some(((days * 24 + number(8, 10)) * 60 + number(10, 12)) * 60 + number(12, 14))
}

#[cfg(test)]
mod tests;

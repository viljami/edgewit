//! `ip` field values (ADR 0035): an IPv4 or IPv6 address is indexed as the 32 hex digits of its 16-byte IPv6 form,
//! IPv4 mapped into `::ffff:0:0/96` as OpenSearch stores it. The text sorts as the addresses do, so a term is an exact
//! match, and a range or a CIDR block is a range of texts.

use std::net::{IpAddr, Ipv6Addr};

/// The indexed form of an address written as text; `None` when it is not one.
#[must_use]
pub fn encode(text: &str) -> Option<String> {
    let address: IpAddr = text.trim().parse().ok()?;
    Some(hex(to_v6(address)))
}

/// The address an indexed form stands for, as OpenSearch writes it: IPv4 dotted, IPv6 compressed.
#[must_use]
pub fn decode(indexed: &str) -> Option<String> {
    let bits = u128::from_str_radix(indexed, 16).ok()?;
    let address = Ipv6Addr::from(bits);
    Some(match address.to_ipv4_mapped() {
        Some(v4) => v4.to_string(),
        None => address.to_string(),
    })
}

/// The 16 bytes of the address an indexed form stands for.
#[must_use]
pub fn octets(indexed: &str) -> Option<[u8; 16]> {
    Some(u128::from_str_radix(indexed, 16).ok()?.to_be_bytes())
}

/// The first and last indexed forms of a CIDR block (`10.0.0.0/8`, `2001:db8::/32`); `None` when the text is not one.
#[must_use]
pub fn cidr(text: &str) -> Option<(String, String)> {
    let (address, prefix) = text.trim().split_once('/')?;
    let address: IpAddr = address.parse().ok()?;
    let prefix: u32 = prefix.parse().ok()?;
    // An IPv4 prefix counts within the mapped address's last 32 bits.
    let prefix = match address {
        IpAddr::V4(_) if prefix <= 32 => prefix + 96,
        IpAddr::V6(_) if prefix <= 128 => prefix,
        _ => return None,
    };
    let bits = u128::from(to_v6(address));
    let host = u128::MAX.checked_shr(prefix).unwrap_or(0);
    Some((hex((bits & !host).into()), hex((bits | host).into())))
}

/// The indexed form of the address after the one `indexed` stands for; `None` after the last.
#[must_use]
pub fn next(indexed: &str) -> Option<String> {
    let bits = u128::from_str_radix(indexed, 16).ok()?;
    bits.checked_add(1).map(|bits| hex(bits.into()))
}

fn to_v6(address: IpAddr) -> Ipv6Addr {
    match address {
        IpAddr::V4(v4) => v4.to_ipv6_mapped(),
        IpAddr::V6(v6) => v6,
    }
}

fn hex(address: Ipv6Addr) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    // Every address of a document comes here, and `format!` takes several times as long.
    let octets = address.octets().into_iter();
    octets
        .flat_map(|octet| [octet >> 4, octet & 15])
        .map(|digit| char::from(DIGITS[usize::from(digit)]))
        .collect()
}

#[cfg(test)]
mod tests;

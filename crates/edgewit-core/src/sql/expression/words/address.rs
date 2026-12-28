//! `cidrmatch`: whether an address is in a range written as `10.0.0.0/8`.

use std::net::{IpAddr, Ipv6Addr};

use crate::sql::expression::eval::Bad;

/// Whether `address` is in `range`. A range whose address has bits after its prefix is only that address, and IPv4
/// addresses are compared as the IPv6 ones they are written as.
pub fn is_within(address: &str, range: &str) -> Result<bool, Bad> {
    let given = number(address).ok_or_else(|| refused("string", address, fault(address)))?;
    let wrong = |why| refused("range string", range, why);
    let (base, prefix) = match range.split_once('/') {
        Some((base, prefix)) => (base, Some(prefix)),
        None => (range, None),
    };
    let from = number(base).ok_or_else(|| wrong(fault(base)))?;
    let bits = if base.contains(':') { 128 } else { 32 };
    let prefix = match prefix {
        Some(prefix) => prefix
            .parse::<u32>()
            .ok()
            .filter(|prefix| *prefix <= bits)
            .ok_or_else(|| {
                wrong("the network prefix bit-length is negative or exceeds the address bit-length")
            })?,
        None => bits,
    };
    let rest = u128::MAX.checked_shr(128 - bits + prefix).unwrap_or(0);
    // Of an IPv4 range only the last 32 bits are free.
    let rest = if from & rest == 0 { rest } else { 0 };
    Ok((from..=from | rest).contains(&given))
}

/// The address as a number, one of IPv4 as the IPv6 address that stands for it.
fn number(text: &str) -> Option<u128> {
    let address = match text.parse::<IpAddr>().ok()? {
        IpAddr::V4(address) => address.to_ipv6_mapped(),
        IpAddr::V6(address) => address,
    };
    Some(Ipv6Addr::to_bits(address))
}

/// What is wrong with a text that is no address.
fn fault(text: &str) -> &'static str {
    if !text.contains(['.', ':']) {
        "validation options do not allow you to specify a non-segmented single value"
    } else if !text.contains(':') && text.split('.').count() < 4 {
        "options do not allow IPv4 address with less than four segments"
    } else if text.contains(':') {
        "invalid address"
    } else if text.split('.').count() > 4 {
        "IPv4 address has too many segments"
    } else if text.split('.').all(|part| part.parse::<u32>().is_ok()) {
        "IPv4 segment too large"
    } else {
        "invalid address"
    }
}

fn refused(what: &str, text: &str, why: &str) -> Bad {
    Bad::of(
        "SemanticCheckException",
        format!(
            "IP address {what} '{text}' is not valid. Error details: {text} IP Address error: {why}"
        ),
    )
}

#[cfg(test)]
mod tests;

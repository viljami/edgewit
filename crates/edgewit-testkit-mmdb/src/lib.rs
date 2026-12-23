//! Writes small `MaxMind` databases (`.mmdb`), for tests of the `geoip` ingest processor: the real ones may not be
//! shipped, and change every week.
//! <https://maxmind.github.io/MaxMind-DB/>

use std::net::IpAddr;

use serde_json::{Value, json};

/// Between the data and the metadata.
const METADATA: &[u8] = b"\xab\xcd\xefMaxMind.com";

/// A side of a node that is not decided yet: no data.
const EMPTY: usize = usize::MAX;

/// What a side of a node points to.
#[derive(Clone, Copy)]
enum Side {
    Node(usize),
    /// An offset in the data, [`EMPTY`] for none.
    Data(usize),
}

/// The bytes of a database of type `kind`, such as `GeoLite2-City`, that has `data` for each of `networks`
/// (`81.2.69.0/24`, `2001:db8::/32`). No network may lie inside one before it.
///
/// # Panics
///
/// On a network that is none, and on data with `null`, or a negative number.
#[must_use]
pub fn database(kind: &str, networks: &[(&str, Value)]) -> Vec<u8> {
    let mut nodes = vec![[Side::Data(EMPTY); 2]];
    let mut data = Vec::new();
    for (network, value) in networks {
        let (bits, length) = bits(network);
        let at = data.len();
        encode(value, &mut data);
        let mut node = 0;
        for depth in 0..length {
            let side = usize::from(bits >> (127 - depth) & 1 == 1);
            if depth + 1 == length {
                nodes[node][side] = Side::Data(at);
                break;
            }
            node = match nodes[node][side] {
                Side::Node(next) => next,
                Side::Data(EMPTY) => {
                    nodes.push([Side::Data(EMPTY); 2]);
                    let next = nodes.len() - 1;
                    nodes[node][side] = Side::Node(next);
                    next
                }
                Side::Data(_) => panic!("{network} lies inside another"),
            };
        }
    }
    let count = nodes.len();
    let mut out = Vec::new();
    for side in nodes.into_iter().flatten() {
        let record = match side {
            Side::Node(node) => node,
            Side::Data(EMPTY) => count,
            Side::Data(at) => count + 16 + at,
        };
        out.extend(&u32::try_from(record).unwrap().to_be_bytes()[1..]);
    }
    out.extend([0; 16]);
    out.extend(data);
    out.extend(METADATA);
    metadata(kind, count, &mut out);
    out
}

/// Appends the metadata of a tree of `nodes` nodes. `MaxMind`'s own readers insist on the type of each number.
fn metadata(kind: &str, nodes: usize, out: &mut Vec<u8>) {
    let numbers = [
        ("binary_format_major_version", 5, 2),
        ("binary_format_minor_version", 5, 0),
        ("ip_version", 5, 6),
        ("record_size", 5, 24),
        ("node_count", 6, nodes),
        ("build_epoch", 9, 1_700_000_000),
    ];
    let texts = [
        ("database_type", json!(kind)),
        ("description", json!({"en": "A test"})),
        ("languages", json!(["en"])),
    ];
    control(7, numbers.len() + texts.len(), out);
    for (key, kind, number) in numbers {
        encode(&json!(key), out);
        let bytes: Vec<u8> = number
            .to_be_bytes()
            .into_iter()
            .skip_while(|byte| *byte == 0)
            .collect();
        control(kind, bytes.len(), out);
        out.extend(bytes);
    }
    for (key, text) in texts {
        encode(&json!(key), out);
        encode(&text, out);
    }
}

/// The address of `network` in 128 bits, an IPv4 one in the last 32, and the length of its prefix there.
fn bits(network: &str) -> (u128, u32) {
    let (address, length) = network.split_once('/').expect("a network has a prefix");
    let length: u32 = length.parse().expect("a prefix is a number");
    match address.parse().expect("a network has an address") {
        IpAddr::V4(address) => (u128::from(address.to_bits()), length + 96),
        IpAddr::V6(address) => (address.to_bits(), length),
    }
}

/// Appends `value` as the data of the format: an integer as `uint32`, any other number as `double`.
fn encode(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Object(map) => {
            control(7, map.len(), out);
            for (key, value) in map {
                encode(&json!(key), out);
                encode(value, out);
            }
        }
        Value::Array(items) => {
            control(11, items.len(), out);
            for item in items {
                encode(item, out);
            }
        }
        Value::String(text) => {
            control(2, text.len(), out);
            out.extend(text.bytes());
        }
        Value::Bool(yes) => control(14, usize::from(*yes), out),
        Value::Number(number) => {
            if let Some(whole) = number.as_u64() {
                control(6, 4, out);
                out.extend(u32::try_from(whole).expect("a uint32").to_be_bytes());
            } else {
                control(3, 8, out);
                out.extend(number.as_f64().expect("a double").to_be_bytes());
            }
        }
        Value::Null => panic!("the format has no null"),
    }
}

/// Appends the control bytes of a value of the type `kind` and `size`.
fn control(kind: u8, size: usize, out: &mut Vec<u8>) {
    let (short, long) = match u8::try_from(size) {
        Ok(size) if size < 29 => (size, None),
        _ => (29, Some(u8::try_from(size - 29).expect("less than 285"))),
    };
    if kind < 8 {
        out.push(kind << 5 | short);
    } else {
        out.extend([short, kind - 7]);
    }
    out.extend(long);
}

#[cfg(test)]
mod tests;

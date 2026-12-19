//! `community_id`: the Community ID (version 1) of a network flow, from its addresses, protocol and ports (or ICMP
//! type and code), seeded with `seed`, as OpenSearch computes it: `1:` and the base64 of a SHA-1 hash.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/community-id/>

use std::net::IpAddr;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;
use sha1::{Digest, Sha1};

use super::{Env, Flow, Step};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, java},
};

/// The protocols OpenSearch computes an ID for: name, IANA number, and whether they have ports.
const PROTOCOLS: [(&str, u8, bool); 5] = [
    ("icmp", 1, false),
    ("tcp", 6, true),
    ("udp", 17, true),
    ("ipv6-icmp", 58, false),
    ("sctp", 132, true),
];

/// ICMP message types that answer each other, which make a flow two-way.
const ICMP_PAIRS: [(u8, u8); 5] = [(0, 8), (13, 14), (15, 16), (10, 9), (17, 18)];
const ICMP_V6_PAIRS: [(u8, u8); 6] = [
    (128, 129),
    (130, 131),
    (133, 134),
    (135, 136),
    (139, 140),
    (144, 145),
];

#[derive(Debug)]
struct CommunityId {
    source_ip: String,
    source_port: Option<String>,
    destination_ip: String,
    destination_port: Option<String>,
    protocol_number: Option<String>,
    protocol: Option<String>,
    icmp_type: Option<String>,
    icmp_code: Option<String>,
    seed: u16,
    target: String,
    ignore_missing: bool,
}

/// Parses `community_id`: `source_ip_field`, `destination_ip_field`, `source_port_field`,
/// `destination_port_field`, `iana_protocol_number_field`, `protocol_field`, `icmp_type_field`, `icmp_code_field`,
/// `seed`, `target_field`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing fields or a seed out of range.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let source_ip = config.string("source_ip_field")?;
    let source_port = config.opt_string("source_port_field")?;
    let destination_ip = config.string("destination_ip_field")?;
    let destination_port = config.opt_string("destination_port_field")?;
    let protocol_number = config.opt_string("iana_protocol_number_field")?;
    let protocol = config.opt_string("protocol_field")?;
    let icmp_type = config.opt_string("icmp_type_field")?;
    let icmp_code = config.opt_string("icmp_code_field")?;
    let seed = config.int("seed", 0)?;
    let Ok(seed) = u16::try_from(seed) else {
        return Err(config.error(Some("seed"), "[seed] seed must be between 0 and 65535"));
    };
    Ok(Box::new(CommunityId {
        source_ip,
        source_port,
        destination_ip,
        destination_port,
        protocol_number,
        protocol,
        icmp_type,
        icmp_code,
        seed,
        target: config
            .opt_string("target_field")?
            .unwrap_or_else(|| "community_id".to_owned()),
        ignore_missing: config.boolean("ignore_missing", false)?,
    }))
}

/// The value at `path`, `None` when it is missing or `null`.
fn optional<'a>(doc: &'a Document, path: &str) -> Option<&'a Value> {
    doc.get(path).ok().filter(|value| !value.is_null())
}

/// The integer at `path`, which must be a `java.lang.Integer` when present.
fn integer(doc: &Document, path: &str) -> Result<Option<i64>, IndexError> {
    match optional(doc, path) {
        None => Ok(None),
        Some(value) if java::type_name(value) == "java.lang.Integer" => Ok(value.as_i64()),
        Some(value) => Err(cast(path, value, "java.lang.Integer")),
    }
}

fn cast(path: &str, value: &Value, to: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "field [{path}] of type [{}] cannot be cast to [{to}]",
        java::type_name(value)
    ))
}

fn illegal(reason: String) -> IndexError {
    IndexError::illegal_argument(reason)
}

impl CommunityId {
    /// The protocol's number and whether it has ports; `None` when it is missing and `ignore_missing` is set.
    fn protocol(&self, doc: &Document) -> Result<Option<(u8, bool)>, IndexError> {
        let number = match self
            .protocol_number
            .as_deref()
            .filter(|path| !path.is_empty())
        {
            Some(path) => integer(doc, path)?,
            None => None,
        };
        let name = match self.protocol.as_deref().filter(|path| !path.is_empty()) {
            Some(path) => match optional(doc, path) {
                None => None,
                Some(Value::String(name)) => Some(name.clone()),
                Some(value) => return Err(cast(path, value, "java.lang.String")),
            },
            None => None,
        };
        if let Some(number) = number {
            return PROTOCOLS
                .iter()
                .find(|(_, code, _)| i64::from(*code) == number)
                .map(|(_, code, ports)| Some((*code, *ports)))
                .ok_or_else(|| illegal(format!("unsupported iana protocol number [{number}]")));
        }
        if let Some(name) = name {
            return PROTOCOLS
                .iter()
                .find(|(known, ..)| known.eq_ignore_ascii_case(&name))
                .map(|(_, code, ports)| Some((*code, *ports)))
                .ok_or_else(|| illegal(format!("unsupported protocol [{name}]")));
        }
        if self.ignore_missing {
            return Ok(None);
        }
        Err(illegal(format!(
            "cannot resolve protocol by neither iana protocol number field [{}] nor protocol name field [{}]",
            self.protocol_number.as_deref().unwrap_or("null"),
            self.protocol.as_deref().unwrap_or("null")
        )))
    }

    fn ip(&self, doc: &Document, path: &str) -> Result<Option<Vec<u8>>, IndexError> {
        let text = match optional(doc, path) {
            None => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(value) => return Err(cast(path, value, "java.lang.String")),
        };
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            if self.ignore_missing {
                return Ok(None);
            }
            return Err(illegal(format!(
                "ip address in the field [{path}] is null or empty"
            )));
        };
        match text.parse::<IpAddr>() {
            Ok(IpAddr::V4(ip)) => Ok(Some(ip.octets().to_vec())),
            Ok(IpAddr::V6(ip)) => Ok(Some(ip.octets().to_vec())),
            Err(_) => Err(illegal(format!(
                "ip address [{text}] in the field [{path}] is not a valid ipv4/ipv6 address"
            ))),
        }
    }

    fn port(&self, doc: &Document, path: Option<&str>) -> Result<Option<u16>, IndexError> {
        let Some(path) = path.filter(|path| !path.is_empty()) else {
            if self.ignore_missing {
                return Ok(None);
            }
            return Err(illegal(
                "both source port and destination port field path cannot be null nor empty"
                    .to_owned(),
            ));
        };
        let Some(port) = integer(doc, path)? else {
            if self.ignore_missing {
                return Ok(None);
            }
            return Err(illegal(format!(
                "both source port and destination port cannot be null, but port in the field path [{path}] is null"
            )));
        };
        // OpenSearch checks against 63335, whatever its message says.
        u16::try_from(port).ok().filter(|port| *port <= 63_335).map(Some).ok_or_else(|| {
            illegal(format!(
                "both source port and destination port must be between 0 and 65535, but port in the field path [{path}] is [{port}]"
            ))
        })
    }

    fn icmp(
        &self,
        doc: &Document,
        path: Option<&str>,
        what: &str,
    ) -> Result<Option<u16>, IndexError> {
        let Some(path) = path.filter(|path| !path.is_empty()) else {
            if self.ignore_missing {
                return Ok(None);
            }
            return Err(illegal(format!(
                "icmp message {what} field path cannot be null nor empty"
            )));
        };
        let Some(value) = integer(doc, path)? else {
            if self.ignore_missing {
                return Ok(None);
            }
            return Err(illegal(format!("icmp message {what} cannot be null")));
        };
        u8::try_from(value)
            .map(|value| Some(u16::from(value)))
            .map_err(|_| illegal(format!("invalid icmp message {what} [{value}]")))
    }
}

impl Step for CommunityId {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let Some((protocol, has_ports)) = self.protocol(doc)? else {
            return Ok(Flow::Continue);
        };
        let Some(mut source) = self.ip(doc, &self.source_ip)? else {
            return Ok(Flow::Continue);
        };
        let Some(mut destination) = self.ip(doc, &self.destination_ip)? else {
            return Ok(Flow::Continue);
        };
        if source.len() != destination.len() {
            return Err(illegal(
                "source ip and destination ip must have same format".to_owned(),
            ));
        }
        let (mut source_port, mut destination_port, mut one_way) = (0, 0, true);
        if has_ports {
            let Some(port) = self.port(doc, self.source_port.as_deref())? else {
                return Ok(Flow::Continue);
            };
            source_port = port;
            let Some(port) = self.port(doc, self.destination_port.as_deref())? else {
                return Ok(Flow::Continue);
            };
            destination_port = port;
        }
        let icmp = protocol == 1 || protocol == 58;
        if icmp {
            let Some(kind) = self.icmp(doc, self.icmp_type.as_deref(), "type")? else {
                return Ok(Flow::Continue);
            };
            source_port = kind;
            let pairs: &[(u8, u8)] = if protocol == 1 {
                &ICMP_PAIRS
            } else {
                &ICMP_V6_PAIRS
            };
            let answer = pairs
                .iter()
                .find_map(|&(left, right)| match u8::try_from(kind) {
                    Ok(kind) if kind == left => Some(right),
                    Ok(kind) if kind == right => Some(left),
                    _ => None,
                });
            if let Some(answer) = answer {
                one_way = false;
                destination_port = u16::from(answer);
            } else {
                let Some(code) = self.icmp(doc, self.icmp_code.as_deref(), "code")? else {
                    return Ok(Flow::Continue);
                };
                destination_port = code;
            }
        }
        let ordered =
            source < destination || (source == destination && source_port < destination_port);
        if !ordered && (!icmp || !one_way) {
            std::mem::swap(&mut source, &mut destination);
            std::mem::swap(&mut source_port, &mut destination_port);
        }
        let mut hash = Sha1::new();
        hash.update(self.seed.to_be_bytes());
        hash.update(&source);
        hash.update(&destination);
        hash.update([protocol, 0]);
        hash.update(source_port.to_be_bytes());
        hash.update(destination_port.to_be_bytes());
        let id = format!("1:{}", STANDARD.encode(hash.finalize()));
        doc.set(&self.target, Value::String(id))?;
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;

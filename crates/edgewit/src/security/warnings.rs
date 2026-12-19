//! The startup warnings about who can reach the API and the cluster transport, and whether passwords cross the
//! network in cleartext.

use std::net::SocketAddr;

/// The startup warning for security turned off on an address other machines can reach, if any.
#[must_use]
pub fn exposure_warning(enabled: bool, bind: SocketAddr) -> Option<String> {
    (!enabled && !bind.ip().is_loopback()).then(|| {
        format!("security is off and {bind} is not a loopback address: anyone who can reach it can read and change every index")
    })
}

/// A warning when the cluster transport on `transport` is reachable from other machines without mutual TLS
/// (`transport.tls.*`): the transport accepts Raft messages and joins, so whoever can reach it can join the cluster as
/// a node.
#[must_use]
pub fn transport_warning(transport: SocketAddr, mutual_tls: bool) -> Option<String> {
    (!mutual_tls && !transport.ip().is_loopback()).then(|| {
        format!(
            "transport.tls is off and the transport on {transport} is not a loopback address: anyone who can reach \
             it can join the cluster as a node and read or change every index; set transport.tls.cert_file, \
             transport.tls.key_file and transport.tls.ca_file"
        )
    })
}

/// The startup warning when passwords would cross the network unencrypted: a non-loopback `bind` and no `tls.*`.
#[must_use]
pub fn cleartext_warning(bind: SocketAddr, tls: bool) -> Option<String> {
    (!tls && !bind.ip().is_loopback()).then(|| {
        format!("tls is off and {bind} is not a loopback address: passwords cross the network unencrypted; set tls.cert_file and tls.key_file, or put a TLS proxy in front")
    })
}

#[cfg(test)]
mod tests;

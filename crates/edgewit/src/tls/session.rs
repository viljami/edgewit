//! What a client and this node agreed on in the TLS handshake of a connection.

use rustls::CommonState;

/// The protocol and the cipher suite of a connection, by the names that OpenSSL and Java give them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Session {
    /// `TLSv1.3`
    pub protocol: Option<String>,
    /// `TLS_AES_128_GCM_SHA256`
    pub cipher: Option<String>,
}

impl Session {
    #[must_use]
    pub fn new(connection: &CommonState) -> Self {
        let protocol = connection.protocol_version();
        let suite = connection.negotiated_cipher_suite();
        Self {
            protocol: protocol
                .and_then(|version| version.as_str())
                .map(|name| name.replace('_', ".")),
            cipher: suite
                .and_then(|suite| suite.suite().as_str())
                .map(|name| name.replacen("TLS13_", "TLS_", 1)),
        }
    }
}

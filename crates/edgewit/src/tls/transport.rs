//! Transport TLS (ADR 0022): mutual TLS between the nodes of a cluster, from `transport.tls.*`. A node presents its
//! certificate both when it serves the transport and when it calls another node, and accepts only peers whose
//! certificate the configured authorities signed. A client checks the server's certificate against the address it
//! dials, so each node's certificate names its transport host (an IP address SAN when nodes are addressed by IP).

use std::sync::Arc;

use rustls::{ClientConfig, ServerConfig};
use tokio_rustls::TlsAcceptor;

use super::{
    authorities, certificates, client_verifier, provider,
    renew::{Identity, details},
};
use crate::config::{ClientAuth, cluster::TransportTls};

/// Both sides of transport TLS.
pub struct Transport {
    /// Serves the transport.
    pub acceptor: TlsAcceptor,
    /// Calls other nodes.
    pub client: ClientConfig,
    pub identity: Arc<Identity>,
}

/// Transport TLS as `transport.tls.*` asks for it; `None` when it is off.
///
/// # Errors
///
/// A file cannot be read or holds nothing usable, or the key does not fit the certificate.
pub fn from_config(tls: &TransportTls) -> Result<Option<Transport>, String> {
    let Some(files) = tls.files() else {
        return Ok(None);
    };
    let ca = "transport.tls.ca_file";
    let trusted = details(&certificates(files.ca, ca)?);
    let identity = Identity::read("transport.tls", files.cert, files.key, trusted)?;
    let roots = authorities(files.ca, ca)?;
    let verifier = client_verifier(files.ca, ca, ClientAuth::Required)?;
    let mut server = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("transport.tls: {err}"))?
        .with_client_cert_verifier(verifier)
        .with_cert_resolver(Arc::<Identity>::clone(&identity));
    server.alpn_protocols = vec![b"http/1.1".to_vec()];
    let client = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("transport.tls: {err}"))?
        .with_root_certificates(roots)
        .with_client_cert_resolver(Arc::<Identity>::clone(&identity));
    Ok(Some(Transport {
        acceptor: TlsAcceptor::from(Arc::new(server)),
        client,
        identity,
    }))
}

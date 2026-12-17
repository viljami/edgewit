//! Transport TLS (ADR 0022): mutual TLS between the nodes of a cluster, from `transport.tls.*`. A node presents its
//! certificate both when it serves the transport and when it calls another node, and accepts only peers whose
//! certificate the configured authorities signed. A client checks the server's certificate against the address it
//! dials, so each node's certificate names its transport host (an IP address SAN when nodes are addressed by IP).

use std::sync::Arc;

use rustls::{ClientConfig, RootCertStore, ServerConfig, server::WebPkiClientVerifier};
use tokio_rustls::TlsAcceptor;

use super::{certificates, private_key, provider};
use crate::config::cluster::TransportTls;

/// Both sides of transport TLS.
pub struct Transport {
    /// Serves the transport.
    pub acceptor: TlsAcceptor,
    /// Calls other nodes.
    pub client: ClientConfig,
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
    let certs = certificates(files.cert, "transport.tls.cert_file")?;
    let key = private_key(files.key, "transport.tls.key_file")?;
    let mut roots = RootCertStore::empty();
    for ca in certificates(files.ca, "transport.tls.ca_file")? {
        roots
            .add(ca)
            .map_err(|err| format!("transport.tls.ca_file holds an unusable certificate: {err}"))?;
    }
    let roots = Arc::new(roots);
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::clone(&roots), provider())
        .build()
        .map_err(|err| format!("transport.tls.ca_file: {err}"))?;
    let mut server = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("transport.tls: {err}"))?
        .with_client_cert_verifier(verifier)
        .with_single_cert(certs.clone(), key.clone_key())
        .map_err(|err| {
            format!("transport.tls.key_file does not fit transport.tls.cert_file: {err}")
        })?;
    server.alpn_protocols = vec![b"http/1.1".to_vec()];
    let client = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("transport.tls: {err}"))?
        .with_root_certificates(roots)
        .with_client_auth_cert(certs, key)
        .map_err(|err| {
            format!("transport.tls.key_file does not fit transport.tls.cert_file: {err}")
        })?;
    Ok(Some(Transport {
        acceptor: TlsAcceptor::from(Arc::new(server)),
        client,
    }))
}

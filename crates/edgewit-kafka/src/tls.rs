//! TLS to a broker.

use std::sync::Arc;

use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName},
};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, client::TlsStream};

use crate::{
    Error, pem,
    security::{Identity, Tls},
};

/// The label of a key that needs a password.
const ENCRYPTED: &str = "ENCRYPTED PRIVATE KEY";

/// What connections are made with, once `tls` is read.
pub fn connector(tls: &Tls) -> Result<TlsConnector, Error> {
    let config = ClientConfig::builder_with_provider(edgewit_crypto::provider())
        .with_safe_default_protocol_versions()
        .map_err(Error::failed)?
        .with_root_certificates(roots(tls.trusted.as_deref())?);
    let config = match &tls.own {
        None => config.with_no_client_auth(),
        Some(Identity { chain, key }) => config
            .with_client_auth_cert(certificates(chain, "the client's certificate")?, read(key)?)
            .map_err(|why| {
                Error::failed(format!("the client's certificate cannot be used: {why}"))
            })?,
    };
    Ok(TlsConnector::from(Arc::new(config)))
}

/// Encrypts `stream` to `host`, once its certificate is checked.
pub async fn encrypt(
    connector: &TlsConnector,
    stream: TcpStream,
    host: &str,
) -> Result<TlsStream<TcpStream>, Error> {
    let name = ServerName::try_from(host.to_owned()).map_err(Error::failed)?;
    connector.connect(name, stream).await.map_err(Error::failed)
}

fn roots(trusted: Option<&str>) -> Result<RootCertStore, Error> {
    let mut roots = RootCertStore::empty();
    match trusted {
        Some(trusted) => {
            for certificate in certificates(trusted, "the trusted certificate")? {
                roots.add(certificate).map_err(Error::failed)?;
            }
        }
        // Some systems have one that cannot be read. The others count.
        None => {
            roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        }
    }
    Ok(roots)
}

fn certificates(text: &str, what: &str) -> Result<Vec<CertificateDer<'static>>, Error> {
    let blocks = pem::blocks(text, "CERTIFICATE").filter(|blocks| !blocks.is_empty());
    let blocks = blocks.ok_or_else(|| Error::failed(format!("{what} is not PEM")))?;
    Ok(blocks.into_iter().map(CertificateDer::from).collect())
}

fn read(key: &str) -> Result<PrivateKeyDer<'static>, Error> {
    if key.contains(ENCRYPTED) {
        return Err(Error::failed(
            "a private key with a password is not supported",
        ));
    }
    let block = pem::blocks(key, "PRIVATE KEY").and_then(|blocks| blocks.into_iter().next());
    block
        .and_then(|block| PrivateKeyDer::try_from(block).ok())
        .ok_or_else(|| Error::failed("the client's private key is not PEM"))
}

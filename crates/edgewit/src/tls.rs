//! HTTPS (ADR 0021): a rustls acceptor from a PEM certificate chain and private key, as OpenSearch's security plugin
//! takes `plugins.security.ssl.http.pemcert_filepath` and `pemkey_filepath`. Clients may speak HTTP/1.1 or HTTP/2
//! (ALPN). The files are read once at startup; a renewed certificate takes a restart.

use std::{path::Path, sync::Arc};

use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use tokio_rustls::TlsAcceptor;

pub use edgewit_crypto::provider;

/// The acceptor `tls.*` asks for; `None` for plain HTTP.
///
/// # Errors
///
/// As [`acceptor`].
pub fn from_config(tls: &crate::config::Tls) -> Result<Option<TlsAcceptor>, String> {
    tls.files()
        .map(|(cert_file, key_file)| acceptor(cert_file, key_file))
        .transpose()
}

/// An acceptor for the certificate chain in `cert_file` and the private key in `key_file`, both PEM.
///
/// # Errors
///
/// A message naming the file that cannot be read or holds no usable certificate or key, or saying that the key does
/// not match the certificate. It never quotes the key.
pub fn acceptor(cert_file: &Path, key_file: &Path) -> Result<TlsAcceptor, String> {
    let certs = certificates(cert_file, "tls.cert_file")?;
    let key = private_key(key_file, "tls.key_file")?;
    // Ring, with rustls's safe protocol versions and suites.
    let mut config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("tls: {err}"))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|err| format!("tls.key_file does not fit tls.cert_file: {err}"))?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// The PEM certificates in `file`, the value of `setting`; at least one.
///
/// # Errors
///
/// A message naming `setting` and the file.
pub fn certificates(file: &Path, setting: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(file)
        .and_then(Iterator::collect)
        .map_err(|err| format!("cannot read {setting} {}: {err}", file.display()))?;
    if certs.is_empty() {
        return Err(format!(
            "{setting} {} holds no PEM certificate",
            file.display()
        ));
    }
    Ok(certs)
}

/// The PEM private key in `file`, the value of `setting`.
///
/// # Errors
///
/// A message naming `setting` and the file; never the key.
pub fn private_key(file: &Path, setting: &str) -> Result<PrivateKeyDer<'static>, String> {
    PrivateKeyDer::from_pem_file(file)
        .map_err(|err| format!("cannot read {setting} {}: {err}", file.display()))
}

pub mod transport;

#[cfg(test)]
mod tests;

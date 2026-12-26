//! HTTPS (ADR 0021): a rustls acceptor from a PEM certificate chain and private key, as OpenSearch's security plugin
//! takes `plugins.security.ssl.http.pemcert_filepath` and `pemkey_filepath`. Clients may speak HTTP/1.1 or HTTP/2
//! (ALPN). The files are read once at startup; a renewed certificate takes a restart.

use std::{path::Path, sync::Arc};

use edgewit_security::authc::{Authc, Method};
use rustls::{
    RootCertStore, ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::{WebPkiClientVerifier, danger::ClientCertVerifier},
};
use tokio_rustls::TlsAcceptor;

pub use edgewit_crypto::provider;

use crate::config::{ClientAuth, Tls};

/// The acceptor `tls.*` asks for; `None` for plain HTTP.
///
/// # Errors
///
/// As [`acceptor`], and for the authorities of client certificates (ADR 0312).
pub fn from_config(tls: &Tls) -> Result<Option<TlsAcceptor>, String> {
    let Some((cert_file, key_file)) = tls.files() else {
        return Ok(None);
    };
    let clients = match &tls.client_ca_file {
        Some(file) => client_verifier(file, "tls.client_ca_file", tls.client_auth)?,
        None => WebPkiClientVerifier::no_client_auth(),
    };
    with_clients(cert_file, key_file, clients).map(Some)
}

/// Refuses to sign users in by client certificates that nothing would check.
///
/// # Errors
///
/// `authc` has a domain for client certificates, and `tls` no authority for them.
pub fn check_clients(tls: &Tls, authc: &Authc) -> Result<(), String> {
    let mut domains = authc.domains.iter();
    match domains.find(|domain| matches!(domain.method, Method::ClientCert(_))) {
        Some(domain) if tls.client_ca_file.is_none() => Err(format!(
            "config.yml: authc.{}: clientcert needs tls.client_ca_file",
            domain.name
        )),
        _ => Ok(()),
    }
}

/// What checks that an authority in `file`, the value of `setting`, signed the certificate of a client, if it shows one or
/// if `auth` requires one.
///
/// # Errors
///
/// A message naming `setting` and what is wrong with the file.
pub fn client_verifier(
    file: &Path,
    setting: &str,
    auth: ClientAuth,
) -> Result<Arc<dyn ClientCertVerifier>, String> {
    let roots = Arc::new(authorities(file, setting)?);
    let verifier = WebPkiClientVerifier::builder_with_provider(roots, provider());
    match auth {
        ClientAuth::Optional => verifier.allow_unauthenticated(),
        ClientAuth::Required => verifier,
    }
    .build()
    .map_err(|err| format!("{setting}: {err}"))
}

/// An acceptor for the certificate chain in `cert_file` and the private key in `key_file`, both PEM.
///
/// # Errors
///
/// A message naming the file that cannot be read or holds no usable certificate or key, or saying that the key does
/// not match the certificate. It never quotes the key.
pub fn acceptor(cert_file: &Path, key_file: &Path) -> Result<TlsAcceptor, String> {
    with_clients(cert_file, key_file, WebPkiClientVerifier::no_client_auth())
}

fn with_clients(
    cert_file: &Path,
    key_file: &Path,
    clients: Arc<dyn ClientCertVerifier>,
) -> Result<TlsAcceptor, String> {
    let certs = certificates(cert_file, "tls.cert_file")?;
    let key = private_key(key_file, "tls.key_file")?;
    // Ring, with rustls's safe protocol versions and suites.
    let mut config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("tls: {err}"))?
        .with_client_cert_verifier(clients)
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

/// The authorities whose PEM certificates are in `file`, the value of `setting`.
///
/// # Errors
///
/// A message naming `setting` and what is wrong with the file.
pub fn authorities(file: &Path, setting: &str) -> Result<RootCertStore, String> {
    let mut roots = RootCertStore::empty();
    for authority in certificates(file, setting)? {
        roots
            .add(authority)
            .map_err(|err| format!("{setting} holds an unusable certificate: {err}"))?;
    }
    Ok(roots)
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

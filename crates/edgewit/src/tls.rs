//! HTTPS (ADR 0021): a rustls acceptor from a PEM certificate chain and private key, as OpenSearch's security plugin
//! takes `plugins.security.ssl.http.pemcert_filepath` and `pemkey_filepath`. Clients may speak HTTP/1.1 or HTTP/2
//! (ALPN). The files are read at the start, and again when an administrator asks for it ([`renew`]).

use std::{path::Path, sync::Arc};

use edgewit_security::{
    authc::{Authc, Method},
    certificate::Details,
};
use rustls::{
    RootCertStore, ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::{WebPkiClientVerifier, danger::ClientCertVerifier},
};
use tokio_rustls::TlsAcceptor;

pub use edgewit_crypto::provider;

use self::{renew::Identity, revoked::Listed};
use crate::config::{ClientAuth, Tls};

/// What serves the API over HTTPS.
pub struct Https {
    pub acceptor: TlsAcceptor,
    pub identity: Arc<Identity>,
}

/// HTTPS as `tls.*` asks for it; `None` for plain HTTP.
///
/// # Errors
///
/// As [`acceptor`], and for the authorities of client certificates (ADR 0312).
pub fn from_config(tls: &Tls) -> Result<Option<Https>, String> {
    let Some((cert_file, key_file)) = tls.files() else {
        return Ok(None);
    };
    let setting = "tls.client_ca_file";
    let (clients, authorities) = match &tls.client_ca_file {
        Some(file) => (
            listed(tls, file, client_verifier(file, setting, tls.client_auth)?)?,
            renew::details(&certificates(file, setting)?),
        ),
        None => (WebPkiClientVerifier::no_client_auth(), Vec::new()),
    };
    with_clients(cert_file, key_file, clients, authorities).map(Some)
}

/// `clients`, which takes the certificates of the authorities in `file`, but for those that `tls.client_crl_file` lists.
fn listed(
    tls: &Tls,
    file: &Path,
    clients: Arc<dyn ClientCertVerifier>,
) -> Result<Arc<dyn ClientCertVerifier>, String> {
    let Some(lists) = &tls.client_crl_file else {
        return Ok(clients);
    };
    let roots = Arc::new(authorities(file, "tls.client_ca_file")?);
    let listed = Listed::new(clients, roots, lists, tls.client_crl_whole_chain)?;
    Ok(Arc::new(listed))
}

/// Refuses to sign users in by client certificates that nothing would check.
///
/// # Errors
///
/// `authc` has a domain for client certificates, and no `tls.client_ca_file` `has_authority` over them.
pub fn check_clients(has_authority: bool, authc: &Authc) -> Result<(), String> {
    let mut domains = authc.domains.iter();
    match domains.find(|domain| matches!(domain.method, Method::ClientCert(_))) {
        Some(domain) if !has_authority => Err(format!(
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
    with_clients(
        cert_file,
        key_file,
        WebPkiClientVerifier::no_client_auth(),
        Vec::new(),
    )
    .map(|https| https.acceptor)
}

fn with_clients(
    cert_file: &Path,
    key_file: &Path,
    clients: Arc<dyn ClientCertVerifier>,
    authorities: Vec<Details>,
) -> Result<Https, String> {
    let identity = Identity::read("tls", cert_file, key_file, authorities)?;
    // Ring, with rustls's safe protocol versions and suites.
    let mut config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|err| format!("tls: {err}"))?
        .with_client_cert_verifier(clients)
        .with_cert_resolver(Arc::<Identity>::clone(&identity));
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(Https {
        acceptor: TlsAcceptor::from(Arc::new(config)),
        identity,
    })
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

pub mod nodes;
pub mod renew;
mod revoked;
pub mod session;
pub mod transport;

#[cfg(test)]
mod tests;

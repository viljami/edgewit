//! Certificates of clients that their authority took back (ADR 0515): the lists in `tls.client_crl_file` are read at the
//! start, and again at the next certificate after the file changed.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

use rustls::{
    CertificateError, DigitallySignedStruct, DistinguishedName, Error, RootCertStore,
    SignatureScheme,
    client::danger::HandshakeSignatureValid,
    pki_types::{CertificateDer, CertificateRevocationListDer, UnixTime, pem::PemObject},
    server::{
        WebPkiClientVerifier,
        danger::{ClientCertVerified, ClientCertVerifier},
    },
};

use super::provider;

const SETTING: &str = "tls.client_crl_file";

/// The first byte of a list that is not PEM.
const DER: u8 = 0x30;

/// Checks certificates as `plain` does, and that no list names them.
#[derive(Debug)]
pub(super) struct Listed {
    plain: Arc<dyn ClientCertVerifier>,
    roots: Arc<RootCertStore>,
    file: PathBuf,
    /// Whether the authorities between are looked up too.
    whole_chain: bool,
    current: Mutex<Current>,
}

/// What the file held when it was last read.
#[derive(Debug)]
struct Current {
    stamp: Option<(SystemTime, u64)>,
    verifier: Arc<dyn ClientCertVerifier>,
}

impl Listed {
    /// # Errors
    ///
    /// A message that says what is wrong with `file`.
    pub(super) fn new(
        plain: Arc<dyn ClientCertVerifier>,
        roots: Arc<RootCertStore>,
        file: &Path,
        whole_chain: bool,
    ) -> Result<Self, String> {
        let current = Current {
            stamp: stamp(file),
            verifier: read(file, &roots, whole_chain)?,
        };
        Ok(Self {
            plain,
            roots,
            file: file.to_owned(),
            whole_chain,
            current: Mutex::new(current),
        })
    }

    /// The check with the lists that the file holds now.
    fn current(&self) -> Result<Arc<dyn ClientCertVerifier>, String> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        let stamp = stamp(&self.file);
        if stamp.is_none() || stamp != current.stamp {
            current.verifier = read(&self.file, &self.roots, self.whole_chain)?;
            current.stamp = stamp;
        }
        Ok(Arc::clone(&current.verifier))
    }
}

/// When `file` changed last, and its size.
fn stamp(file: &Path) -> Option<(SystemTime, u64)> {
    let metadata = fs::metadata(file).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// A check with the lists in `file`. A certificate of an authority that has no list there which is still valid is
/// refused, as Java refuses it.
fn read(
    file: &Path,
    roots: &Arc<RootCertStore>,
    whole_chain: bool,
) -> Result<Arc<dyn ClientCertVerifier>, String> {
    let failed = |why: String| format!("cannot read {SETTING} {}: {why}", file.display());
    let bytes = fs::read(file).map_err(|err| failed(err.to_string()))?;
    let lists = if bytes.first() == Some(&DER) {
        vec![CertificateRevocationListDer::from(bytes)]
    } else {
        CertificateRevocationListDer::pem_slice_iter(&bytes)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| failed(err.to_string()))?
    };
    if lists.is_empty() {
        return Err(failed("it holds no list".to_owned()));
    }
    let verifier = WebPkiClientVerifier::builder_with_provider(Arc::clone(roots), provider())
        .with_crls(lists)
        .enforce_revocation_expiration();
    let verifier = if whole_chain {
        verifier
    } else {
        verifier.only_check_end_entity_revocation()
    };
    verifier.build().map_err(|err| failed(err.to_string()))
}

impl ClientCertVerifier for Listed {
    fn client_auth_mandatory(&self) -> bool {
        self.plain.client_auth_mandatory()
    }

    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        self.plain.root_hint_subjects()
    }

    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<ClientCertVerified, Error> {
        let verifier = self.current().map_err(|err| {
            tracing::error!("no certificate of a client counts: {err}");
            Error::from(CertificateError::UnknownRevocationStatus)
        })?;
        verifier.verify_client_cert(end_entity, intermediates, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.plain.verify_tls12_signature(message, cert, signature)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.plain.verify_tls13_signature(message, cert, signature)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.plain.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests;

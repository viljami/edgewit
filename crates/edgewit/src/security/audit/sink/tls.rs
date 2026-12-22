//! The TLS of the audit sinks that send over HTTP, of forwarding (ADR 0129) and of remote reindexes (ADR 0136): the
//! authorities they trust (PEM files, else the system's), how much of the server's certificate they check, and the
//! certificate they show, as the plugin's sinks take `pemtrustedcas_filepath`, `webhook.ssl.verify`,
//! `verify_hostnames` and `pemcert_filepath` / `pemkey_filepath`.

use std::{path::Path, sync::Arc};

use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
};

use crate::tls::{certificates, private_key, provider};

/// How much of the server's certificate is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verify {
    /// Its chain and its host name.
    Full,
    /// Its chain only (`verify_hostnames: false`).
    Chain,
    /// Nothing (`webhook.ssl.verify: false`).
    Nothing,
}

/// A file and the setting that names it.
pub type File<'a> = (&'a Path, &'static str);

/// The client TLS of a sink.
///
/// # Errors
///
/// A file that cannot be read, named by its setting, or a key that does not fit its certificate.
pub fn config(
    authorities: &[File<'_>],
    verify: Verify,
    identity: Option<(File<'_>, File<'_>)>,
) -> Result<ClientConfig, String> {
    let provider = provider();
    let mut roots = RootCertStore::empty();
    for (file, setting) in authorities {
        for cert in certificates(file, setting)? {
            roots
                .add(cert)
                .map_err(|err| format!("{setting} {}: {err}", file.display()))?;
        }
    }
    if authorities.is_empty() {
        let found = rustls_native_certs::load_native_certs();
        for error in &found.errors {
            tracing::warn!("a trusted authority could not be read: {error}");
        }
        roots.add_parsable_certificates(found.certs);
    }
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(|err| err.to_string())?;
    let builder = if verify == Verify::Full {
        builder.with_root_certificates(roots)
    } else {
        let chain = (verify == Verify::Chain)
            .then(|| {
                WebPkiServerVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
                    .build()
                    .map_err(|err| err.to_string())
            })
            .transpose()?;
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Lenient { chain, provider }))
    };
    match identity {
        None => Ok(builder.with_no_client_auth()),
        Some(((cert_file, cert_setting), (key_file, key_setting))) => {
            let certs = certificates(cert_file, cert_setting)?;
            let key = private_key(key_file, key_setting)?;
            builder
                .with_client_auth_cert(certs, key)
                .map_err(|err| format!("{key_setting} does not fit {cert_setting}: {err}"))
        }
    }
}

/// A verifier that checks a certificate's chain but not its host name, or nothing at all, while still checking the
/// handshake's signatures.
#[derive(Debug)]
struct Lenient {
    /// The chain's verifier; `None` trusts any certificate.
    chain: Option<Arc<WebPkiServerVerifier>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for Lenient {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        let Some(chain) = &self.chain else {
            return Ok(ServerCertVerified::assertion());
        };
        match chain.verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now) {
            Err(Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            other => other,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

#[cfg(test)]
mod tests;

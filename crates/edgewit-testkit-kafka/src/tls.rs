//! Certificates for a broker and its clients, and TLS with them.

use std::{net::TcpStream, sync::Arc};

use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use rustls::{
    RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    server::WebPkiClientVerifier,
};

/// An authority, and what it signed for the broker at `127.0.0.1` and for a client, as PEM.
#[derive(Debug, Clone)]
pub struct Certificates {
    pub authority: String,
    pub client: String,
    pub client_key: String,
    broker: String,
    broker_key: String,
}

impl Certificates {
    /// Makes new ones for a broker that is called `host`.
    ///
    /// # Panics
    ///
    /// They cannot be made.
    #[must_use]
    pub fn of(host: &str) -> Self {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().expect("a key");
        let authority = CertifiedIssuer::self_signed(params, key).expect("an authority");
        let sign = |name: &str| {
            let key = KeyPair::generate().expect("a key");
            let params = CertificateParams::new(vec![name.to_owned()]).expect("a name");
            let signed = params.signed_by(&key, &authority).expect("a certificate");
            (signed.pem(), key.serialize_pem())
        };
        let (broker, broker_key) = sign(host);
        let (client, client_key) = sign("reader");
        Self {
            authority: authority.pem(),
            client,
            client_key,
            broker,
            broker_key,
        }
    }

    pub(crate) fn config(&self, asks_for_certificates: bool) -> Arc<ServerConfig> {
        let read =
            |pem: &str| CertificateDer::from_pem_slice(pem.as_bytes()).expect("a certificate");
        let provider = edgewit_crypto::provider();
        let config = ServerConfig::builder_with_provider(Arc::clone(&provider))
            .with_safe_default_protocol_versions()
            .expect("TLS");
        let config = if asks_for_certificates {
            let mut roots = RootCertStore::empty();
            roots.add(read(&self.authority)).expect("an authority");
            let verifier = WebPkiClientVerifier::builder_with_provider(roots.into(), provider);
            config.with_client_cert_verifier(verifier.build().expect("a verifier"))
        } else {
            config.with_no_client_auth()
        };
        let key = PrivateKeyDer::from_pem_slice(self.broker_key.as_bytes()).expect("a key");
        let config = config.with_single_cert(vec![read(&self.broker)], key);
        Arc::new(config.expect("a certificate that fits the key"))
    }
}

pub fn accept(
    config: Arc<ServerConfig>,
    stream: TcpStream,
) -> StreamOwned<ServerConnection, TcpStream> {
    StreamOwned::new(ServerConnection::new(config).expect("TLS"), stream)
}

//! Client certificates on a real connection.

use std::{path::Path, sync::Arc};

use axum::{Extension, Router, routing::get};
use edgewit_security::certificate::Certificate;
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair};
use rstest::rstest;
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, PrivateKeyDer, ServerName},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::TlsConnector;

use crate::config::{ClientAuth, Tls};

type Shown = Option<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)>;

fn authority() -> CertifiedIssuer<'static, KeyPair> {
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap()
}

/// The certificate of `name` that `authority` signed, and its key.
fn signed(
    authority: &CertifiedIssuer<'static, KeyPair>,
    name: &str,
) -> (rcgen::Certificate, KeyPair) {
    let mut params = CertificateParams::new(vec![name.to_owned()]).unwrap();
    params.distinguished_name = rcgen::DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, name);
    let key = KeyPair::generate().unwrap();
    (params.signed_by(&key, authority).unwrap(), key)
}

/// What a server that takes the certificates of `authority` says to a client that shows `shown`.
async fn answer(
    dir: &Path,
    authority: &CertifiedIssuer<'static, KeyPair>,
    auth: ClientAuth,
    shown: Shown,
) -> String {
    let (cert, key) = signed(authority, "localhost");
    let write = |name: &str, pem: String| {
        let path = dir.join(name);
        std::fs::write(&path, pem).unwrap();
        Some(path)
    };
    let tls = Tls {
        cert_file: write("cert.pem", cert.pem()),
        key_file: write("key.pem", key.serialize_pem()),
        client_ca_file: write("ca.pem", authority.pem()),
        client_auth: auth,
        ..Tls::default()
    };
    let who = |certificate: Option<Extension<Arc<Certificate>>>| async move {
        certificate.map_or_else(|| "nobody".to_owned(), |known| known.principal.clone())
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let acceptor = crate::tls::from_config(&tls).unwrap().unwrap().acceptor;
    let app = Router::new().route("/", get(who));
    tokio::spawn(super::super::serve_tls(
        listener,
        app,
        acceptor,
        std::future::pending(),
    ));

    let mut roots = RootCertStore::empty();
    roots.add(authority.der().clone()).unwrap();
    let config = ClientConfig::builder_with_provider(crate::tls::provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots);
    let config = match shown {
        Some((chain, key)) => config.with_client_auth_cert(chain, key).unwrap(),
        None => config.with_no_client_auth(),
    };
    let tcp = TcpStream::connect(addr).await.unwrap();
    let name = ServerName::try_from("localhost").unwrap();
    let mut answer = Vec::new();
    if let Ok(mut stream) = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
    {
        let request = b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
        // A server that does not take the certificate says so only after the client is done.
        let _ = stream.write_all(request).await;
        let _ = stream.read_to_end(&mut answer).await;
    }
    let answer = String::from_utf8_lossy(&answer);
    answer.lines().last().unwrap_or("refused").to_owned()
}

#[rstest]
#[case::known(ClientAuth::Optional, Some(true), "CN=ann")]
#[case::required(ClientAuth::Required, Some(true), "CN=ann")]
#[case::unknown(ClientAuth::Optional, Some(false), "refused")]
#[case::none(ClientAuth::Optional, None, "nobody")]
#[case::missing(ClientAuth::Required, None, "refused")]
#[tokio::test]
async fn a_certificate_of_a_known_authority_goes_with_the_request(
    #[case] auth: ClientAuth,
    #[case] is_known: Option<bool>,
    #[case] expected: &str,
) {
    let dir = tempfile::tempdir().unwrap();
    let (known, other) = (authority(), authority());
    let shown = is_known.map(|is_known| {
        let (cert, key) = signed(if is_known { &known } else { &other }, "ann");
        let key = PrivateKeyDer::try_from(key.serialize_der()).unwrap();
        (vec![cert.der().clone()], key)
    });
    assert_eq!(answer(dir.path(), &known, auth, shown).await, expected);
}

//! The sinks' TLS against a server whose self-signed certificate names `localhost`.

use std::path::PathBuf;

use rstest::rstest;
use serde_json::json;
use tempfile::TempDir;

use crate::{
    config::audit::{Audit, AuditType, WebhookFormat},
    security::audit::sink::{external::External, webhook::Webhook},
};

/// An HTTPS server answering `200` to everything, its port, and the PEM file of its certificate.
async fn https() -> (u16, PathBuf, TempDir) {
    let dir = tempfile::tempdir().expect("dir");
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("cert");
    let cert = dir.path().join("cert.pem");
    let key = dir.path().join("key.pem");
    std::fs::write(&cert, certified.cert.pem()).expect("cert file");
    std::fs::write(&key, certified.signing_key.serialize_pem()).expect("key file");
    let acceptor = crate::tls::acceptor(&cert, &key).expect("acceptor");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let app = axum::Router::new().fallback(|| async { r#"{"errors":false,"items":[]}"# });
    tokio::spawn(crate::serve::serve_tls(
        listener,
        app,
        acceptor,
        std::future::pending(),
    ));
    (port, cert, dir)
}

#[rstest]
#[case::trusted_authority(true, true, true)]
#[case::system_authorities_only(true, false, false)]
#[case::verify_off(false, false, true)]
#[tokio::test]
async fn a_webhook_trusts_its_authorities_or_anything_without_verify(
    #[case] verify: bool,
    #[case] with_ca: bool,
    #[case] sent: bool,
) {
    let (port, cert, _dir) = https().await;
    let mut audit = Audit {
        kind: AuditType::Webhook,
        ..Audit::default()
    };
    audit.webhook.url = Some(format!("https://localhost:{port}/hook"));
    audit.webhook.format = WebhookFormat::Json;
    audit.webhook.ssl.verify = verify;
    audit.webhook.ssl.pemtrustedcas_filepath = with_ca.then_some(cert);
    let webhook = Webhook::new(&audit).expect("webhook");
    let result = webhook
        .send(&json!({"audit_category": "FAILED_LOGIN"}))
        .await;
    assert_eq!(result.is_ok(), sent, "{result:?}");
}

#[rstest]
#[case::host_named("localhost", true, true)]
#[case::host_not_named("127.0.0.1", true, false)]
#[case::host_not_checked("127.0.0.1", false, true)]
#[tokio::test]
async fn an_external_cluster_is_checked_by_host_name_unless_turned_off(
    #[case] host: &str,
    #[case] verify_hostnames: bool,
    #[case] written: bool,
) {
    let (port, cert, _dir) = https().await;
    let audit = Audit {
        kind: AuditType::ExternalOpensearch,
        http_endpoints: vec![format!("{host}:{port}")],
        enable_ssl: true,
        verify_hostnames,
        pemtrustedcas_filepath: Some(cert),
        ..Audit::default()
    };
    let external = External::new(&audit).expect("external");
    let result = external.write("audit", &[json!({})]).await;
    assert_eq!(result.is_ok(), written, "{result:?}");
}

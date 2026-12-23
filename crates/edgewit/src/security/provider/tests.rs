//! Signing in with the keys of an identity provider that runs in the test.

use std::{
    path::Path,
    sync::{
        RwLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{Router, extract::State, http::StatusCode, routing::get};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use edgewit_security::{audit::AuditConfig, authc};
use ring::{
    rand::SystemRandom,
    signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair as _},
};
use rstest::rstest;
use serde_json::json;

use super::*;
use crate::security::{
    fetch::{LONGEST, SHORTEST},
    tests::fixture::{file, fixture_with},
};

/// A key of the provider.
struct Signer {
    id: &'static str,
    pair: EcdsaKeyPair,
}

impl Signer {
    fn new(id: &'static str) -> Self {
        let (random, algorithm) = (SystemRandom::new(), &ECDSA_P256_SHA256_FIXED_SIGNING);
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(algorithm, &random).expect("a key");
        let pair = EcdsaKeyPair::from_pkcs8(algorithm, pkcs8.as_ref(), &random).expect("the key");
        Self { id, pair }
    }

    fn jwk(&self) -> Value {
        let point = self.pair.public_key().as_ref();
        json!({
            "kty": "EC",
            "crv": "P-256",
            "kid": self.id,
            "x": URL_SAFE_NO_PAD.encode(&point[1..33]),
            "y": URL_SAFE_NO_PAD.encode(&point[33..]),
        })
    }

    fn token(&self) -> String {
        let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let header = json!({"alg": "ES256", "kid": self.id});
        let signed = format!("{}.{}", part(&header), part(&json!({"sub": "ann"})));
        let signature = self.pair.sign(&SystemRandom::new(), signed.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(signature.expect("a signature"));
        format!("{signed}.{signature}")
    }
}

/// What the provider answers, and how often it was asked for its keys.
#[derive(Clone, Default)]
struct Answers {
    discovery: Arc<RwLock<Value>>,
    keys: Arc<RwLock<Option<Value>>>,
    asked: Arc<AtomicUsize>,
}

impl Answers {
    fn set(&self, signers: &[&Signer]) {
        let keys: Vec<Value> = signers.iter().map(|signer| signer.jwk()).collect();
        *self.keys.write().unwrap() = Some(json!({ "keys": keys }));
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }

    fn app(&self) -> Router {
        Router::new()
            .route(
                "/.well-known/openid-configuration",
                get(async |State(answers): State<Self>| {
                    answers.discovery.read().unwrap().to_string()
                }),
            )
            .route(
                "/keys",
                get(async |State(answers): State<Self>| {
                    answers.asked.fetch_add(1, Ordering::Relaxed);
                    match &*answers.keys.read().unwrap() {
                        Some(keys) => (StatusCode::OK, keys.to_string()),
                        None => (StatusCode::BAD_GATEWAY, String::new()),
                    }
                }),
            )
            .with_state(self.clone())
    }

    /// Starts it over HTTP, and gives its address.
    async fn start(&self) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        *self.discovery.write().unwrap() = json!({"jwks_uri": format!("{url}/keys")});
        let app = self.app();
        tokio::spawn(async move { axum::serve(listener, app).await });
        url
    }
}

/// The domains with one named `id`, of the type `kind` with the settings `config`.
fn authc(dir: &Path, kind: &str, config: &Value) -> Authc {
    let domain = json!({
        "http_authenticator": {"type": kind, "config": config},
        "authentication_backend": {"type": "noop"},
    });
    let text = json!({
        "_meta": {"type": "config", "config_version": 2},
        "config": {"dynamic": {"authc": {"id": domain}}},
    });
    authc::parse(&text.to_string(), dir, &|_| None).expect("the domains")
}

/// The provider at `url`, found through its discovery document.
fn discovered(url: &str) -> Providers {
    let config = json!({"openid_connect_url": format!("{url}/.well-known/openid-configuration")});
    Providers::new(&authc(Path::new(""), "openid", &config)).expect("providers")
}

/// Whether one of the keys that `providers` give signed `token`.
async fn takes(providers: &Providers, token: &str) -> bool {
    let token = Token::read(token).expect("a token");
    token.is_signed_by(&providers.keys("id", &token).await)
}

async fn pass(time: Duration) {
    tokio::time::pause();
    tokio::time::advance(time).await;
    tokio::time::resume();
}

#[tokio::test]
async fn keys_are_fetched_once_and_again_when_a_token_names_another() {
    let (answers, old, new) = (Answers::default(), Signer::new("old"), Signer::new("new"));
    answers.set(&[&old]);
    let providers = discovered(&answers.start().await);

    assert!(takes(&providers, &old.token()).await);
    assert!(takes(&providers, &old.token()).await);
    assert_eq!(answers.asked(), 1);

    pass(Duration::from_secs(600)).await;
    assert!(takes(&providers, &old.token()).await);
    assert_eq!(answers.asked(), 1, "kept for an hour");

    // A key that the provider does not have makes one more request, not one for each token.
    for _ in 0..3 {
        assert!(!takes(&providers, &new.token()).await);
    }
    assert_eq!(answers.asked(), 2);

    answers.set(&[&new]);
    assert!(!takes(&providers, &new.token()).await, "asked just now");
    pass(SHORTEST).await;
    assert!(takes(&providers, &new.token()).await);
    assert!(!takes(&providers, &old.token()).await);
    assert_eq!(answers.asked(), 3);
}

#[tokio::test]
async fn keys_are_renewed_and_stay_while_the_provider_is_away() {
    let (answers, key) = (Answers::default(), Signer::new("a"));
    let providers = discovered(&answers.start().await);
    assert!(!takes(&providers, &key.token()).await, "it answers 502");

    answers.set(&[&key]);
    pass(SHORTEST).await;
    assert!(takes(&providers, &key.token()).await);
    *answers.keys.write().unwrap() = None;
    pass(LONGEST).await;
    assert!(takes(&providers, &key.token()).await);
    assert_eq!(answers.asked(), 3);

    answers.set(&[]);
    pass(SHORTEST).await;
    assert!(!takes(&providers, &key.token()).await, "taken back");
}

#[tokio::test]
async fn many_tokens_at_once_ask_once() {
    let (answers, key) = (Answers::default(), Signer::new("a"));
    answers.set(&[&key]);
    let providers = discovered(&answers.start().await);
    let token = key.token();
    let all = futures_util::future::join_all((0..20).map(|_| takes(&providers, &token))).await;
    assert_eq!((all, answers.asked()), (vec![true; 20], 1));
}

#[rstest]
#[case::no_key_set(json!({"issuer": "a"}))]
#[case::no_address(json!({"jwks_uri": "keys"}))]
#[case::no_document(json!("text"))]
#[tokio::test]
async fn a_discovery_document_without_keys_signs_nobody_in(#[case] document: Value) {
    let (answers, key) = (Answers::default(), Signer::new("a"));
    answers.set(&[&key]);
    let url = answers.start().await;
    *answers.discovery.write().unwrap() = document;
    assert!(!takes(&discovered(&url), &key.token()).await);
    assert_eq!(answers.asked(), 0);
}

/// The provider's certificate names `localhost`.
#[rstest]
#[case::trusted("localhost", json!({"pemtrustedcas_filepath": "cert.pem"}), true)]
#[case::unknown_authority("localhost", json!({}), false)]
#[case::another_name("127.0.0.1", json!({"pemtrustedcas_filepath": "cert.pem"}), false)]
#[case::name_not_checked("127.0.0.1", json!({"pemtrustedcas_filepath": "cert.pem", "verify_hostnames": false}), true)]
#[tokio::test]
async fn an_https_provider_is_checked(
    #[case] host: &str,
    #[case] tls: Value,
    #[case] expected: bool,
) {
    let dir = tempfile::tempdir().unwrap();
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let files = [dir.path().join("cert.pem"), dir.path().join("key.pem")];
    std::fs::write(&files[0], certified.cert.pem()).unwrap();
    std::fs::write(&files[1], certified.signing_key.serialize_pem()).unwrap();
    let acceptor = crate::tls::acceptor(&files[0], &files[1]).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (answers, key) = (Answers::default(), Signer::new("a"));
    answers.set(&[&key]);
    *answers.discovery.write().unwrap() =
        json!({"jwks_uri": format!("http://127.0.0.1:{port}/keys")});
    let app = answers.app();
    tokio::spawn(crate::serve::serve_tls(
        listener,
        app,
        acceptor,
        std::future::pending(),
    ));

    let url = format!("https://{host}:{port}");
    let config = json!({"jwks_uri": format!("{url}/keys"), "jwks": tls});
    let providers = Providers::new(&authc(dir.path(), "jwt", &config)).expect("providers");
    assert_eq!(takes(&providers, &key.token()).await, expected);

    // Keys do not come over http:// when the document came over https://.
    let discovery = format!("{url}/.well-known/openid-configuration");
    let config = json!({"openid_connect_url": discovery, "openid_connect_idp": tls});
    let authc = authc(dir.path(), "openid", &config);
    let provider = &Providers::new(&authc).expect("providers").0["id"];
    let why = provider.place.fetch().await.expect_err("refused");
    assert_eq!(why.contains("without https://"), expected, "{why}");
}

#[rstest]
#[case::no_file(json!({"pemtrustedcas_filepath": "none.pem"}), "authc.id: cannot read pemtrustedcas_filepath")]
#[case::no_certificate(
    json!({"enable_ssl_client_auth": true, "pemcert_filepath": "a.pem", "pemkey_filepath": "b.pem"}),
    "cannot read pemcert_filepath"
)]
#[case::no_identity(json!({"enable_ssl_client_auth": true}), "enable_ssl_client_auth needs pemcert_filepath")]
fn files_that_are_missing_stop_the_start(#[case] tls: Value, #[case] why: &str) {
    let dir = tempfile::tempdir().unwrap();
    let config = json!({"openid_connect_url": "https://id", "openid_connect_idp": tls});
    let refusal = Providers::new(&authc(dir.path(), "openid", &config)).err();
    let refusal = refusal.expect("refused");
    assert!(refusal.contains(why), "{refusal}");
}

#[tokio::test]
async fn a_token_of_the_provider_signs_in() {
    let (answers, key, other) = (Answers::default(), Signer::new("a"), Signer::new("a"));
    answers.set(&[&key]);
    let url = answers.start().await;
    let domains = format!(
        "config: {{dynamic: {{authc: {{id: {{http_authenticator: {{type: openid, config: {{openid_connect_url: \
         '{url}/.well-known/openid-configuration'}}}}, authentication_backend: {{type: noop}}}}}}}}}}"
    );
    let files = [("config.yml", file("config", &domains))];
    let fixture = fixture_with(&files, |_: AuditConfig| None);
    for (signer, expected) in [(&key, StatusCode::OK), (&other, StatusCode::UNAUTHORIZED)] {
        let bearer = format!("Bearer {}", signer.token());
        let request = fixture.server.get("/_plugins/_security/authinfo");
        let answer = request.add_header("authorization", bearer).await;
        answer.assert_status(expected);
    }
}

/// A provider that takes connections and never answers, and how many it took.
async fn hanging() -> (Providers, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    tokio::spawn(async move {
        let mut open = Vec::new();
        while let Ok((connection, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::Relaxed);
            open.push(connection);
        }
    });
    (discovered(&url), asked)
}

/// Each would wait for as long as the provider may take, one after the other.
#[tokio::test(start_paused = true)]
async fn all_who_wait_for_a_provider_that_hangs_wait_once() {
    let (providers, asked) = hanging().await;
    let token = Signer::new("a").token();
    let start = tokio::time::Instant::now();

    let all = futures_util::future::join_all((0..20).map(|_| takes(&providers, &token))).await;

    assert_eq!(all, [false; 20]);
    assert!(start.elapsed() < 2 * SHORTEST, "{:?}", start.elapsed());
    assert_eq!(asked.load(Ordering::Relaxed), 1);
}

/// Else anyone could keep the keys from everyone: ask with a token of any key, and hang up.
#[tokio::test]
async fn a_client_that_hangs_up_does_not_end_what_others_wait_for() {
    let (answers, key) = (Answers::default(), Signer::new("a"));
    answers.set(&[&key]);
    let providers = discovered(&answers.start().await);
    let token = key.token();

    {
        let first = std::pin::pin!(takes(&providers, &token));
        assert!(futures_util::poll!(first).is_pending());
    }
    assert!(takes(&providers, &token).await);
    assert_eq!(answers.asked(), 1);
}

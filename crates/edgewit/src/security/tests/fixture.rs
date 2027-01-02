//! The server of the security layer's tests: the full API behind the layer, seeded from YAML files.

use std::{fs, net::SocketAddr, sync::Arc};

use axum::{
    Router,
    extract::{ConnectInfo, Request},
    middleware,
};
use axum_test::TestServer;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_core::{catalog::Catalog, engine::Engine};
use edgewit_security::{Security, apitoken, certificate::Certificate};
use tempfile::TempDir;

use super::{MAPPING, ROLES, Settings, USERS};
use crate::config::security::Kerberos;
use crate::nodes::neural_stats::Counter;
use crate::{
    alerting::run,
    detectors::job,
    forward::{Forwarder, run::Source},
    node::Node,
    security::{
        Layer,
        audit::Auditor,
        methods::{Methods, Place},
        protect, store,
        tokens::Tokens,
    },
    tls::{nodes::Nodes, renew::Certificates, session::Session},
};

/// A bcrypt hash of the test users' password with 4 rounds, so tests stay fast.
pub const HASH: &str = "$2b$04$kvQPRrRp1LwUqzrRiFrPM.sKVcgLzfN4eU9FDAxiVI6CkPnOvOefS";

/// The header that names the client's address (`ip:port`) in a test, as the connection does in the server. A request
/// without it comes from an unknown client.
pub const PEER: &str = "x-test-peer";

/// The header with the certificate (DER in base64) that the client showed over TLS, as the connection has it in the server;
/// empty if it showed none.
pub const CERTIFICATE: &str = "x-test-certificate";

async fn connected(mut request: Request) -> Request {
    let peer = request.headers().get(PEER).map(|value| {
        let text = value.to_str().expect("peer");
        text.parse::<SocketAddr>().expect("peer address")
    });
    if let Some(peer) = peer {
        request.extensions_mut().insert(ConnectInfo(peer));
    }
    let Some(value) = request.headers().get(CERTIFICATE).cloned() else {
        return request;
    };
    request.extensions_mut().insert(Session {
        protocol: Some("TLSv1.3".to_owned()),
        cipher: Some("TLS_AES_128_GCM_SHA256".to_owned()),
    });
    if !value.is_empty() {
        let der = STANDARD.decode(value).expect("base64");
        let certificate = Certificate::new(&[der]).expect("a certificate");
        request.extensions_mut().insert(Arc::new(certificate));
    }
    request
}

/// A server with the full API behind the layer, and the directories it lives in.
pub struct Fixture {
    pub server: TestServer,
    pub dirs: (TempDir, TempDir),
    /// The certificates of the server, which has none at first.
    pub certificates: Arc<Certificates>,
    /// What the jobs of the node work with.
    source: Source,
    /// The API without sign-in.
    open: Router,
}

impl Fixture {
    /// This server, with the jobs that run monitors and detectors, which give the node an API of its own.
    pub fn with_monitors(self) -> Self {
        run::start(self.source.clone(), self.open.clone());
        job::start(self.source.clone(), self.open.clone());
        self
    }
}

/// A security configuration file of `kind` with `body`, `HASH` standing for the test users' hash.
pub fn file(kind: &str, body: &str) -> String {
    format!(
        "_meta:\n  type: {kind}\n  config_version: 2\n{}",
        body.replace("HASH", HASH)
    )
}

pub fn fixture() -> Fixture {
    fixture_with(&[], |_| None)
}

/// A server whose `security.config_dir` also holds `extra` files (name, text), and whose layer records audit events with
/// the auditor `audit` makes from the loaded audit configuration, if any.
pub fn fixture_with(
    extra: &[(&str, String)],
    audit: impl FnOnce(edgewit_security::audit::AuditConfig) -> Option<Auditor>,
) -> Fixture {
    fixture_with_tokens(extra, audit, apitoken::Settings::default())
}

/// [`fixture_with`], with API keys under `tokens` (ADR 0089).
pub fn fixture_with_tokens(
    extra: &[(&str, String)],
    audit: impl FnOnce(edgewit_security::audit::AuditConfig) -> Option<Auditor>,
    tokens: apitoken::Settings,
) -> Fixture {
    let config_dir = tempfile::tempdir().expect("config dir");
    fs::write(
        config_dir.path().join("internal_users.yml"),
        file("internalusers", USERS),
    )
    .expect("users");
    fs::write(config_dir.path().join("roles.yml"), file("roles", ROLES)).expect("roles");
    fs::write(
        config_dir.path().join("roles_mapping.yml"),
        file("rolesmapping", MAPPING),
    )
    .expect("mapping");
    for (name, text) in extra {
        fs::write(config_dir.path().join(name), text).expect("extra file");
    }
    let data_dir = tempfile::tempdir().expect("data dir");
    let keytab = config_dir.path().join("http.keytab");
    fs::write(&keytab, edgewit_testkit_kerberos::keytab()).expect("keytab");
    let settings = Settings {
        enabled: true,
        config_dir: Some(config_dir.path().to_owned()),
        kerberos: Kerberos {
            acceptor_principal: vec![edgewit_testkit_kerberos::SERVICE.to_owned()],
            acceptor_keytab_filepath: Some(keytab),
        },
        // A file with nodes is only read where the REST API may change them.
        nodes_dn: vec!["CN=node".to_owned()],
        nodes_dn_dynamic_config_enabled: extra.iter().any(|(name, _)| *name == "nodes_dn.yml"),
        ..Settings::default()
    };
    let (config, store) = store::load(&settings, data_dir.path(), None).expect("load");
    let audit_config = store::load_audit(&settings, &store).expect("audit");
    let allowlist = store::load_allowlist(&settings, &store).expect("allowlist");
    let catalog = Arc::new(Catalog::open(data_dir.path()).expect("catalog"));
    let engine = Arc::new(Engine::new(catalog, data_dir.path(), 15 << 20));
    engine.recover().expect("recover");
    let security = Arc::new(Security::new(config, settings.policy().expect("policy")));
    let tokens = Tokens::load(&data_dir.path().join(store::DIR), tokens).expect("tokens");
    let place = Place {
        config_dir: settings.config_dir.clone(),
        kerberos: settings.kerberos.clone(),
        has_client_authority: true,
    };
    let methods = Methods::load(&store, &place).expect("ways to sign in");
    let certificates = Arc::<Certificates>::default();
    let nodes = store::load_nodes_dn(&settings, data_dir.path()).expect("nodes");
    let node = Node {
        nodes: Arc::new(Nodes::new(&settings, nodes)),
        cluster_name: "ship".to_owned(),
        certificates: Some(Arc::clone(&certificates)),
        data_dir: data_dir.path().to_owned(),
        forwarder: Arc::new(Forwarder::with_security()),
        ..Node::default()
    };
    let mut layer = Layer::new(security, Arc::clone(&engine), store, &settings)
        .with_methods(methods, place)
        .on_node(&node)
        .with_allowlist(allowlist)
        .with_tokens(tokens);
    if let Some(auditor) = audit(audit_config) {
        layer = layer.with_auditor(auditor);
    }
    let counter = Counter::of(&node);
    let layer = Arc::new(layer);
    let _ = node.forwarder.security.set(Arc::clone(&layer));
    let source = Source {
        engine: Arc::clone(&engine),
        node: Arc::new(node),
        cluster: None,
    };
    let open = crate::app_with(Arc::clone(&engine), Arc::clone(&source.node));
    let protected = protect(open.clone(), layer);
    let protected = crate::indexed_shapes::layer(protected, Arc::default());
    let protected = crate::neural_queries::layer(protected, engine, counter);
    let protected = crate::wildcards::layer(protected.layer(middleware::map_request(connected)));
    let app = crate::term_vectors::layer(crate::rank_eval::layer(crate::search_templates::layer(
        protected,
    )));
    let noted = |mut request: Request| async {
        crate::security::allowlist_api::note(&mut request);
        request
    };
    let server = TestServer::new(app.layer(middleware::map_request(noted)));
    Fixture {
        server,
        dirs: (config_dir, data_dir),
        certificates,
        source,
        open,
    }
}

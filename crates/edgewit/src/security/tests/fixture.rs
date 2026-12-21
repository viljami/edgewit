//! The server of the security layer's tests: the full API behind the layer, seeded from YAML files.

use std::{fs, sync::Arc};

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use edgewit_security::Security;
use tempfile::TempDir;

use super::{HASH, MAPPING, ROLES, Settings, USERS};
use crate::security::{Layer, audit::Auditor, protect, store};

/// A server with the full API behind the layer, and the directories it lives in.
pub struct Fixture {
    pub server: TestServer,
    pub _dirs: (TempDir, TempDir),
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
    let settings = Settings {
        enabled: true,
        config_dir: Some(config_dir.path().to_owned()),
        ..Settings::default()
    };
    let (config, store) = store::load(&settings, data_dir.path(), None).expect("load");
    let audit_config = store::load_audit(&settings, &store).expect("audit");
    let catalog = Arc::new(Catalog::open(data_dir.path()).expect("catalog"));
    let engine = Arc::new(Engine::new(catalog, data_dir.path(), 15 << 20));
    engine.recover().expect("recover");
    let security = Arc::new(Security::new(config, settings.policy()));
    let mut layer = Layer::new(security, Arc::clone(&engine), store, &settings);
    if let Some(auditor) = audit(audit_config) {
        layer = layer.with_auditor(auditor);
    }
    let server = TestServer::new(protect(crate::app(engine), Arc::new(layer)));
    Fixture {
        server,
        _dirs: (config_dir, data_dir),
    }
}

use rustls::{ClientConfig, ServerConfig};

use super::provider;

#[test]
fn the_provider_is_consistent_and_builds_both_ends() {
    let provider = provider();
    assert!(!provider.cipher_suites.is_empty());
    assert!(!provider.kx_groups.is_empty());
    assert!(
        ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .is_ok()
    );
    assert!(
        ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .is_ok()
    );
}

#[test]
fn the_provider_draws_random_bytes() {
    let mut bytes = [0_u8; 32];
    provider().secure_random.fill(&mut bytes).unwrap();
    assert_ne!(bytes, [0_u8; 32]);
}

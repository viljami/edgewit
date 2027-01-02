//! What OpenSearch 3.10.1 does with the same files: it closes the connection of a client whose certificate is listed, or
//! whose authority has no list.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use rcgen::{
    BasicConstraints, CertificateParams, CertificateRevocationListParams, CertifiedIssuer, DnType,
    IsCa, KeyIdMethod, KeyPair, KeyUsagePurpose, RevokedCertParams, SerialNumber, date_time_ymd,
};
use rstest::rstest;
use rustls::pki_types::{CertificateDer, UnixTime};
use tempfile::TempDir;

use crate::{
    config::{ClientAuth, Tls},
    tls::{authorities, client_verifier, listed},
};

type Authority = CertifiedIssuer<'static, KeyPair>;

/// An authority named `name`, which `by` signed if it is given.
fn authority(name: &str, serial: u64, by: Option<&Authority>) -> Authority {
    let mut params = CertificateParams::default();
    params.distinguished_name.push(DnType::CommonName, name);
    params.serial_number = Some(SerialNumber::from(serial));
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let key = KeyPair::generate().unwrap();
    match by {
        Some(by) => CertifiedIssuer::signed_by(params, key, by).unwrap(),
        None => CertifiedIssuer::self_signed(params, key).unwrap(),
    }
}

fn certificate(authority: &Authority, serial: u64) -> CertificateDer<'static> {
    let mut params = CertificateParams::default();
    params.serial_number = Some(SerialNumber::from(serial));
    let key = KeyPair::generate().unwrap();
    params.signed_by(&key, authority).unwrap().der().clone()
}

/// The list of `authority`, which takes back the certificates `serials` and holds until the year `until`.
fn list(authority: &Authority, serials: &[u64], until: i32) -> rcgen::CertificateRevocationList {
    let revoked = |&serial: &u64| RevokedCertParams {
        serial_number: SerialNumber::from(serial),
        revocation_time: date_time_ymd(2026, 1, 1),
        reason_code: None,
        invalidity_date: None,
    };
    CertificateRevocationListParams {
        this_update: date_time_ymd(2025, 1, 1),
        next_update: date_time_ymd(until, 1, 1),
        crl_number: SerialNumber::from(1),
        issuing_distribution_point: None,
        revoked_certs: serials.iter().map(revoked).collect(),
        key_identifier_method: KeyIdMethod::Sha256,
    }
    .signed_by(authority)
    .unwrap()
}

/// The first of July 2026.
fn now() -> UnixTime {
    UnixTime::since_unix_epoch(std::time::Duration::from_secs(1_782_864_000))
}

struct Server {
    dir: TempDir,
    tls: Tls,
}

impl Server {
    fn new(authority: &Authority, whole_chain: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("ca.pem"), authority.pem()).unwrap();
        let tls = Tls {
            client_crl_file: Some(dir.path().join("lists")),
            client_crl_whole_chain: whole_chain,
            ..Tls::default()
        };
        Self { dir, tls }
    }

    fn lists(&self) -> PathBuf {
        self.dir.path().join("lists")
    }

    fn verifier(&self) -> Result<Arc<dyn rustls::server::danger::ClientCertVerifier>, String> {
        let ca: &Path = &self.dir.path().join("ca.pem");
        authorities(ca, "ca").unwrap();
        listed(
            &self.tls,
            ca,
            client_verifier(ca, "ca", ClientAuth::Optional)?,
        )
    }

    /// Why the certificate at the head of `chain` does not count, if it does not.
    fn refusal(&self, chain: &[CertificateDer<'static>]) -> Option<String> {
        let refused = self
            .verifier()
            .unwrap()
            .verify_client_cert(&chain[0], &chain[1..], now());
        refused.err().map(|err| err.to_string())
    }
}

#[rstest]
#[case::not_listed(&[7], 2030, None)]
#[case::listed(&[7, 2], 2030, Some("invalid peer certificate: Revoked"))]
#[case::a_list_of_old(&[7], 2026, Some("certificate revocation list expired"))]
fn a_certificate_counts_unless_it_is_listed(
    #[case] serials: &[u64],
    #[case] until: i32,
    #[case] expected: Option<&str>,
    #[values(false, true)] is_pem: bool,
) {
    let authority = authority("one", 1, None);
    let server = Server::new(&authority, false);
    let list = list(&authority, serials, until);
    let bytes = if is_pem {
        list.pem().unwrap().into_bytes()
    } else {
        list.der().to_vec()
    };
    fs::write(server.lists(), bytes).unwrap();

    let refusal = server.refusal(&[certificate(&authority, 2)]);

    match expected {
        None => assert_eq!(refusal, None),
        Some(expected) => {
            let refusal = refusal.expect("a refusal");
            assert!(refusal.contains(expected), "{refusal}");
        }
    }
}

#[test]
fn a_certificate_of_an_authority_without_a_list_does_not_count() {
    let (authority, other) = (authority("one", 1, None), authority("two", 1, None));
    let server = Server::new(&authority, false);
    fs::write(server.lists(), list(&other, &[], 2030).pem().unwrap()).unwrap();

    let refusal = server.refusal(&[certificate(&authority, 2)]);

    assert_eq!(
        refusal.as_deref(),
        Some("invalid peer certificate: UnknownRevocationStatus")
    );
}

/// An authority between that was taken back counts until the whole chain is looked up.
#[rstest]
#[case::the_end(false, true)]
#[case::the_whole_chain(true, false)]
fn the_authorities_between(#[case] whole_chain: bool, #[case] counts: bool) {
    let root = authority("root", 1, None);
    let between = authority("between", 5, Some(&root));
    let server = Server::new(&root, whole_chain);
    let lists = [list(&root, &[5], 2030), list(&between, &[], 2030)];
    fs::write(
        server.lists(),
        lists.map(|list| list.pem().unwrap()).concat(),
    )
    .unwrap();

    let chain = [certificate(&between, 2), between.der().clone()];

    assert_eq!(server.refusal(&chain).is_none(), counts);
}

#[test]
fn the_file_is_read_again_when_it_changes() {
    let authority = authority("one", 1, None);
    let server = Server::new(&authority, false);
    let write = |serials: &[u64]| {
        let list = list(&authority, serials, 2030);
        fs::write(server.lists(), list.pem().unwrap()).unwrap();
    };
    write(&[]);
    let verifier = server.verifier().unwrap();
    let shown = certificate(&authority, 2);
    let counts = || verifier.verify_client_cert(&shown, &[], now()).is_ok();
    assert!(counts());

    write(&[2]);
    assert!(!counts());
    write(&[]);
    assert!(counts());
    fs::remove_file(server.lists()).unwrap();
    assert!(!counts());
    write(&[]);
    assert!(counts());
}

#[rstest]
#[case::no_list("", "it holds no list")]
#[case::not_a_list("0x", "")]
fn a_file_that_cannot_be_used_stops_the_start(#[case] text: &str, #[case] expected: &str) {
    let authority = authority("one", 1, None);
    let server = Server::new(&authority, false);
    let begins = format!(
        "cannot read tls.client_crl_file {}: ",
        server.lists().display()
    );
    let missing = server.verifier().unwrap_err();
    assert!(missing.starts_with(&begins), "{missing}");

    fs::write(server.lists(), text).unwrap();

    let refusal = server.verifier().unwrap_err();
    assert!(
        refusal.starts_with(&begins) && refusal.contains(expected),
        "{refusal}"
    );
}

#[test]
fn clients_without_a_certificate_and_the_names_of_authorities_stay_as_they_are() {
    let authority = authority("one", 1, None);
    let server = Server::new(&authority, false);
    fs::write(server.lists(), list(&authority, &[], 2030).pem().unwrap()).unwrap();

    let verifier = server.verifier().unwrap();

    assert!(!verifier.client_auth_mandatory());
    assert_eq!(verifier.root_hint_subjects().len(), 1);
    assert!(!verifier.supported_verify_schemes().is_empty());
}

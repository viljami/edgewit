//! The certificates this node shows (ADR 0399): read when it starts, and again when an administrator asks for it. New
//! connections then get the new certificate, and those that are open go on with the old one.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, PoisonError, RwLock},
};

use edgewit_security::certificate::Details;
use rustls::{
    SignatureScheme,
    client::ResolvesClientCert,
    pki_types::CertificateDer,
    server::{ClientHello, ResolvesServerCert},
    sign::CertifiedKey,
};

use super::{certificates, private_key, provider};

/// A certificate and its key, with the files they come from.
#[derive(Debug)]
pub struct Identity {
    /// What the settings of the files start with: `tls` or `transport.tls`.
    settings: &'static str,
    cert_file: PathBuf,
    key_file: PathBuf,
    current: RwLock<Arc<CertifiedKey>>,
    /// Those whose certificates it trusts.
    authorities: Vec<Details>,
}

impl Identity {
    /// The certificate in `cert_file` with the key in `key_file`, which `<settings>.cert_file` and `.key_file` name.
    ///
    /// # Errors
    ///
    /// A message naming the file that cannot be read or holds no usable certificate or key, or saying that the key does
    /// not match the certificate. It never quotes the key.
    pub fn read(
        settings: &'static str,
        cert_file: &Path,
        key_file: &Path,
        authorities: Vec<Details>,
    ) -> Result<Arc<Self>, String> {
        let current = read(settings, cert_file, key_file)?;
        Ok(Arc::new(Self {
            settings,
            cert_file: cert_file.to_owned(),
            key_file: key_file.to_owned(),
            current: RwLock::new(current),
            authorities,
        }))
    }

    /// Reads the files again. The certificate stays as it was if they cannot be used.
    ///
    /// # Errors
    ///
    /// As [`Self::read`], and for a certificate that is not valid at `now` (ISO 8601) or that is another's: clients and
    /// other nodes know this node by its names.
    pub fn renew(&self, now: &str) -> Result<(), String> {
        let new = read(self.settings, &self.cert_file, &self.key_file)?;
        fits(&self.details(), &details(&new.cert), now)?;
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = new;
        Ok(())
    }

    fn current(&self) -> Arc<CertifiedKey> {
        let current = self.current.read().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(&current)
    }

    /// The chain that the node shows, its own certificate first.
    #[must_use]
    pub fn details(&self) -> Vec<Details> {
        details(&self.current().cert)
    }

    /// The details of the authorities whose certificates it trusts.
    #[must_use]
    pub fn authorities(&self) -> &[Details] {
        &self.authorities
    }
}

/// The details of the certificates in `chain` that can be read.
pub(super) fn details(chain: &[CertificateDer<'_>]) -> Vec<Details> {
    let read = |certificate: &CertificateDer<'_>| Details::new(certificate);
    chain.iter().filter_map(read).collect()
}

/// Whether the certificates `new` can take the place of `old` at `now`. The messages are OpenSearch's.
fn fits(old: &[Details], new: &[Details], now: &str) -> Result<(), String> {
    if let Some(early) = new.iter().find(|new| now < new.not_before.as_str()) {
        return Err(format!("NotBefore: {}", early.not_before));
    }
    if let Some(late) = new.iter().find(|new| now > new.not_after.as_str()) {
        return Err(format!("NotAfter: {}", late.not_after));
    }
    same("Subject DNs", old, new, |details| &details.subject_dn)?;
    same("Issuer DNs", old, new, |details| &details.issuer_dn)?;
    same("SANs", old, new, |details| &details.san)
}

fn same(
    what: &str,
    old: &[Details],
    new: &[Details],
    value: impl Fn(&Details) -> &String,
) -> Result<(), String> {
    let sorted = |certificates: &[Details]| {
        let mut values: Vec<&str> = certificates.iter().map(|one| value(one).as_str()).collect();
        values.sort_unstable();
        values.join(", ")
    };
    let (old, new) = (sorted(old), sorted(new));
    if old == new {
        return Ok(());
    }
    Err(format!(
        "New certificates do not have valid {what}. Current {what}: [{old}] new {what}: [{new}]"
    ))
}

fn read(settings: &str, cert_file: &Path, key_file: &Path) -> Result<Arc<CertifiedKey>, String> {
    let certs = certificates(cert_file, &format!("{settings}.cert_file"))?;
    let key = private_key(key_file, &format!("{settings}.key_file"))?;
    let key = CertifiedKey::from_der(certs, key, &provider())
        .map_err(|err| format!("{settings}.key_file does not fit {settings}.cert_file: {err}"))?;
    Ok(Arc::new(key))
}

impl ResolvesServerCert for Identity {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.current())
    }
}

impl ResolvesClientCert for Identity {
    fn resolve(&self, _: &[&[u8]], _: &[SignatureScheme]) -> Option<Arc<CertifiedKey>> {
        Some(self.current())
    }

    fn has_certs(&self) -> bool {
        true
    }
}

/// The certificates of this node: that of its API and that of its transport, when they have one.
#[derive(Debug, Default)]
pub struct Certificates {
    pub http: OnceLock<Arc<Identity>>,
    pub transport: OnceLock<Arc<Identity>>,
}

#[cfg(test)]
pub(crate) mod tests;

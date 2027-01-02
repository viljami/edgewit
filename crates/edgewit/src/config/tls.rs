//! `tls.*` (ADR 0021, ADR 0312).

use std::path::PathBuf;

use serde::Deserialize;

/// `tls.*` (ADR 0021): HTTPS from a PEM certificate chain and its private key. Both or neither.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tls {
    pub cert_file: Option<PathBuf>,
    pub key_file: Option<PathBuf>,
    /// The authorities whose client certificates count (ADR 0312).
    pub client_ca_file: Option<PathBuf>,
    pub client_auth: ClientAuth,
    /// The lists of certificates that those authorities took back, PEM or DER (ADR 0515), as
    /// `plugins.security.ssl.http.crl.file_path`.
    pub client_crl_file: Option<PathBuf>,
    /// Whether the authorities between are looked up in them too; the opposite of
    /// `plugins.security.ssl.http.crl.check_only_end_entities`.
    pub client_crl_whole_chain: bool,
}

/// Whether a client must show a certificate of an authority in `tls.client_ca_file`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClientAuth {
    #[default]
    Optional,
    Required,
}

impl Tls {
    /// The certificate and key files, when HTTPS is on.
    #[must_use]
    pub fn files(&self) -> Option<(&std::path::Path, &std::path::Path)> {
        Some((self.cert_file.as_deref()?, self.key_file.as_deref()?))
    }

    /// The setting that does not fit the others, and why.
    pub(super) fn check(&self) -> Option<(&'static str, &'static str)> {
        let has_authority = self.client_ca_file.is_some();
        match (&self.cert_file, &self.key_file) {
            (Some(_), None) => Some(("tls.key_file", "is needed with tls.cert_file")),
            (None, Some(_)) => Some(("tls.cert_file", "is needed with tls.key_file")),
            (None, None) if has_authority => {
                Some(("tls.cert_file", "is needed with tls.client_ca_file"))
            }
            _ if self.client_auth == ClientAuth::Required && !has_authority => {
                Some(("tls.client_ca_file", "is needed with tls.client_auth"))
            }
            _ if self.client_crl_file.is_some() && !has_authority => {
                Some(("tls.client_ca_file", "is needed with tls.client_crl_file"))
            }
            _ if self.client_crl_whole_chain && self.client_crl_file.is_none() => Some((
                "tls.client_crl_file",
                "is needed with tls.client_crl_whole_chain",
            )),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests;

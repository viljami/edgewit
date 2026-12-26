//! Users who sign in with a Kerberos ticket (ADR 0313), in the header `Authorization: Negotiate`.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_security::{
    authc::{Authc, Method},
    kerberos::{Acceptor, Name},
};

use crate::config::security::Kerberos;

/// This service with its keys, if a domain of `authc` needs them.
///
/// # Errors
///
/// A setting that is missing, or a keytab that cannot be used.
pub fn acceptor(authc: &Authc, settings: &Kerberos) -> Result<Option<Acceptor>, String> {
    let mut domains = authc.domains.iter();
    let is_kerberos = |method: &Method| matches!(method, Method::Kerberos(_));
    let Some(domain) = domains.find(|domain| is_kerberos(&domain.method)) else {
        return Ok(None);
    };
    let (principals, Some(file)) = (
        &settings.acceptor_principal,
        &settings.acceptor_keytab_filepath,
    ) else {
        return Err(missing(&domain.name));
    };
    if principals.is_empty() {
        return Err(missing(&domain.name));
    }
    let setting = "security.kerberos.acceptor_keytab_filepath";
    let bytes = std::fs::read(file)
        .map_err(|err| format!("cannot read {setting} {}: {err}", file.display()))?;
    let acceptor = Acceptor::new(principals, &bytes)
        .map_err(|why| format!("{setting} {} {why}", file.display()))?;
    Ok(Some(acceptor))
}

fn missing(domain: &str) -> String {
    format!(
        "config.yml: authc.{domain}: kerberos needs security.kerberos.acceptor_principal and \
         security.kerberos.acceptor_keytab_filepath"
    )
}

/// The token of an `Authorization` header with the scheme `Negotiate`, which is case-insensitive.
pub fn token(authorization: &str) -> Option<&str> {
    let (scheme, token) = authorization.trim().split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("negotiate")
        .then_some(token.trim())
}

/// Who sent `token` to the domain `domain` at the time `now`, if `acceptor` takes it.
pub fn name(acceptor: Option<&Acceptor>, domain: &str, token: &str, now: i64) -> Option<Name> {
    let accepted = match STANDARD.decode(token) {
        Ok(token) => acceptor?.accept(&token, now),
        Err(_) => Err("it is no base64"),
    };
    accepted
        .inspect_err(|why| tracing::debug!("{domain}: the token is refused: {why}"))
        .ok()
}

#[cfg(test)]
mod tests;

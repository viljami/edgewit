//! The service side of Kerberos: who sends a token, by the keys that the service shares with its Kerberos server
//! (ADR 0313). It never asks that server, so it needs no address of one.

mod crypto;
mod keytab;
mod message;

use std::{
    collections::BTreeSet,
    fmt,
    sync::{Mutex, PoisonError},
};

use ring::digest;

use self::{
    keytab::Entry,
    message::{Authenticator, Encrypted, Request, Ticket},
};

/// By how many seconds the clocks of a client and the service may differ (RFC 4120 §8.2).
const SKEW: i64 = 300;

/// What is encrypted is good for one purpose only (RFC 4120 §7.5.1).
const TICKET: u32 = 2;
const AUTHENTICATOR: u32 = 11;

/// The name of a user or a service: `ann@EXAMPLE.COM` or `HTTP/search.example.com@EXAMPLE.COM`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub realm: String,
    pub parts: Vec<String>,
}

impl Name {
    /// The name without its realm, a backslash before characters that have a meaning in one.
    #[must_use]
    pub fn local(&self) -> String {
        let parts: Vec<String> = self.parts.iter().map(|part| escaped(part)).collect();
        parts.join("/")
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.local(), self.realm)
    }
}

fn escaped(part: &str) -> String {
    let mut text = String::new();
    for character in part.chars() {
        if matches!(character, '/' | '@' | '\\') {
            text.push('\\');
        }
        text.push(character);
    }
    text
}

/// Why a token is refused.
pub type Refusal = &'static str;

/// A service with its keys.
#[derive(Debug)]
pub struct Acceptor {
    keys: Vec<Entry>,
    /// The requests that were accepted, each with the second until which its time would still do.
    seen: Mutex<BTreeSet<(i64, Vec<u8>)>>,
}

impl Acceptor {
    /// The service with the names `principals`, with or without their realm, whose keys are in the keytab `bytes`. `*` stands
    /// for every name in it.
    ///
    /// # Errors
    ///
    /// The file is no keytab, or has no key for one of the names.
    pub fn new(principals: &[String], bytes: &[u8]) -> Result<Self, String> {
        let entries = keytab::read(bytes).ok_or("is no keytab")?;
        let is_named = |entry: &Entry, name: &str| {
            name == "*" || name == entry.service.local() || name == entry.service.to_string()
        };
        for name in principals {
            if !entries.iter().any(|entry| is_named(entry, name)) {
                return Err(format!("has no AES key for [{name}]"));
            }
        }
        let is_wanted = |entry: &Entry| principals.iter().any(|name| is_named(entry, name));
        Ok(Self {
            keys: entries.into_iter().filter(is_wanted).collect(),
            seen: Mutex::default(),
        })
    }

    /// Who sent `token` at the time `now`, in seconds since 1970. The same token is good once.
    ///
    /// # Errors
    ///
    /// Why the token shows nobody.
    pub fn accept(&self, token: &[u8], now: i64) -> Result<Name, Refusal> {
        let request = Request::new(token).ok_or("it is no Kerberos request")?;
        let ticket = self
            .open(&request)
            .ok_or("no key of the keytab opens its ticket")?;
        let ticket = Ticket::new(&ticket).ok_or("its ticket cannot be read")?;
        let Encrypted { bytes, .. } = request.authenticator;
        let shown = ticket.session.decrypt(AUTHENTICATOR, bytes);
        let shown = shown.ok_or("its sender does not have the key of the ticket")?;
        let shown = Authenticator::new(&shown).ok_or("its authenticator cannot be read")?;
        if shown.client != ticket.client {
            return Err("the ticket is that of somebody else");
        }
        if ticket.is_invalid || now < ticket.start.saturating_sub(SKEW) {
            return Err("its ticket is not good yet");
        }
        if now > ticket.end.saturating_add(SKEW) {
            return Err("its ticket has expired");
        }
        if !ticket.is_trusted {
            return Err("nobody checked the realms that its ticket came through");
        }
        if now.abs_diff(shown.time) > SKEW.unsigned_abs() {
            return Err("the clock of its sender differs by more than 5 minutes");
        }
        let sum = digest::digest(&digest::SHA256, bytes).as_ref().to_vec();
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        *seen = seen.split_off(&(now, Vec::new()));
        if !seen.insert((shown.time.saturating_add(SKEW), sum)) {
            return Err("it was used before");
        }
        Ok(ticket.client)
    }

    /// The text of the ticket in `request`.
    fn open(&self, request: &Request<'_>) -> Option<Vec<u8>> {
        let ticket = &request.ticket;
        let mut keys = self.keys.iter().filter(|entry| {
            entry.service == request.service
                && entry.kind == ticket.kind
                && ticket
                    .version
                    .is_none_or(|version| version == i64::from(entry.version))
        });
        keys.find_map(|entry| entry.key.as_ref()?.decrypt(TICKET, ticket.bytes))
    }
}

#[cfg(test)]
mod tests;

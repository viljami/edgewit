//! Failed-login rate limiting per client address, as OpenSearch's security plugin does it with an `ip` auth failure
//! listener: a client that fails [`ALLOWED_TRIES`] times within [`TIME_WINDOW`] is blocked for [`BLOCK_EXPIRY`],
//! and while it is blocked its credentials are not even checked. The plugin's defaults for that listener are the
//! limits here. At most [`MAX_TRACKED`] clients are remembered, so a flood of addresses cannot exhaust memory: when
//! the table is full, the oldest entries go first.

use std::{
    collections::HashMap,
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

/// Failed logins a client may have within [`TIME_WINDOW`] before it is blocked.
pub const ALLOWED_TRIES: u32 = 10;
/// The window failed logins are counted in.
pub const TIME_WINDOW: Duration = Duration::from_secs(3600);
/// How long a blocked client stays blocked.
pub const BLOCK_EXPIRY: Duration = Duration::from_secs(600);
/// The most clients remembered at once.
pub const MAX_TRACKED: usize = 100_000;

/// One client's failed logins.
#[derive(Debug, Clone, Copy)]
struct Entry {
    /// When the first failure of the current window happened.
    since: Instant,
    failures: u32,
    /// Until when the client is blocked, if it is.
    blocked_until: Option<Instant>,
}

/// The failed logins of every client, by address.
#[derive(Debug, Default)]
pub struct Lockout {
    clients: Mutex<HashMap<IpAddr, Entry>>,
}

impl Lockout {
    /// Whether `client` is blocked at `now`.
    #[must_use]
    pub fn is_blocked(&self, client: IpAddr, now: Instant) -> bool {
        self.lock()
            .get(&client)
            .and_then(|entry| entry.blocked_until)
            .is_some_and(|until| now < until)
    }

    /// Counts a failed login of `client` at `now`. Returns whether this failure blocked it.
    pub fn fail(&self, client: IpAddr, now: Instant) -> bool {
        let mut clients = self.lock();
        if !clients.contains_key(&client) && clients.len() >= MAX_TRACKED {
            forget_oldest(&mut clients, now);
        }
        let entry = clients.entry(client).or_insert(Entry {
            since: now,
            failures: 0,
            blocked_until: None,
        });
        if entry.blocked_until.is_some_and(|until| now >= until)
            || now.duration_since(entry.since) >= TIME_WINDOW
        {
            *entry = Entry {
                since: now,
                failures: 0,
                blocked_until: None,
            };
        }
        entry.failures += 1;
        if entry.failures >= ALLOWED_TRIES && entry.blocked_until.is_none() {
            entry.blocked_until = Some(now + BLOCK_EXPIRY);
            return true;
        }
        false
    }

    /// How many clients are remembered.
    #[must_use]
    pub fn tracked(&self) -> usize {
        self.lock().len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<IpAddr, Entry>> {
        self.clients
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Makes room in a full table: drops every entry whose window and block have passed, and when none has, the one
/// whose window started first.
fn forget_oldest(clients: &mut HashMap<IpAddr, Entry>, now: Instant) {
    clients.retain(|_, entry| {
        now.duration_since(entry.since) < TIME_WINDOW
            || entry.blocked_until.is_some_and(|until| now < until)
    });
    if clients.len() >= MAX_TRACKED
        && let Some(oldest) = clients
            .iter()
            .min_by_key(|(_, entry)| entry.since)
            .map(|(client, _)| *client)
    {
        clients.remove(&oldest);
    }
}

#[cfg(test)]
mod tests;

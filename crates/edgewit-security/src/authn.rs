//! Authentication against the internal users, with OpenSearch's authentication cache: a user who sent the right
//! password is remembered for an hour (`plugins.security.cache.ttl_minutes: 60`), so bcrypt runs once per hour per
//! credential instead of on every request. Any change to the configuration empties the cache.
//!
//! The cache key is a SHA-256 of a per-process random salt, the client's address, the user name and the password;
//! neither the password nor an unsalted hash of it is kept.

use std::{
    collections::{BTreeSet, HashMap},
    net::IpAddr,
    sync::{Arc, Mutex, PoisonError, RwLock},
    time::{Duration, Instant},
};

use ring::digest::{SHA256, digest};

use crate::{
    apitoken::ApiToken, mask, model::SecurityConfig, password, password::Policy,
    privileges::Privileges, statics, user::User,
};

/// How long a checked credential is remembered.
const TTL: Duration = Duration::from_secs(3600);

/// The most credentials remembered; past it the cache starts over.
const MAX_CACHED: usize = 10_000;

/// Checked credentials by key: when they were checked, and whom they authenticate.
type Cache = HashMap<[u8; 32], (Instant, Arc<Subject>)>;

/// An authenticated user and what its roles allow.
#[derive(Debug, Clone)]
pub struct Subject {
    pub user: User,
    pub privileges: Privileges,
}

impl Subject {
    /// The roles mapped to the user.
    #[must_use]
    pub fn roles(&self) -> &BTreeSet<String> {
        self.privileges.roles()
    }
}

/// The security configuration in force and the authentication cache.
#[derive(Debug)]
pub struct Security {
    config: RwLock<Arc<SecurityConfig>>,
    cache: Mutex<Cache>,
    salt: [u8; 32],
    policy: Policy,
    /// The salt and default algorithm of field masking.
    masking: mask::Config,
}

impl Security {
    /// Security with `config`, which must already hold the built-in roles and action groups.
    #[must_use]
    pub fn new(config: SecurityConfig, policy: Policy) -> Self {
        let mut salt = [0_u8; 32];
        let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut salt);
        Self {
            config: RwLock::new(Arc::new(config)),
            cache: Mutex::new(HashMap::new()),
            salt,
            policy,
            masking: mask::Config::default(),
        }
    }

    /// The same, masking fields with `masking` (`plugins.security.compliance.salt` and
    /// `plugins.security.masked_fields.algorithm.default`).
    #[must_use]
    pub fn with_masking(mut self, masking: mask::Config) -> Self {
        self.masking = masking;
        self
    }

    /// The configuration in force.
    #[must_use]
    pub fn config(&self) -> Arc<SecurityConfig> {
        Arc::clone(&self.config.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The password policy for new passwords.
    #[must_use]
    pub fn policy(&self) -> Policy {
        self.policy
    }

    /// Puts `config` in force and forgets every cached credential, so a changed password or role counts at once.
    /// The built-in roles and action groups are added when missing.
    pub fn replace(&self, mut config: SecurityConfig) {
        config
            .roles
            .extend(statics::roles().iter().map(|(n, r)| (n.clone(), r.clone())));
        config.action_groups.extend(
            statics::action_groups()
                .iter()
                .map(|(n, g)| (n.clone(), g.clone())),
        );
        *self.config.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(config);
        self.forget();
    }

    /// Forgets every cached credential, so that the next request of each user signs it in anew.
    pub fn forget(&self) {
        self.lock_cache().clear();
    }

    /// The subject for a credential checked within the last hour, without running bcrypt.
    #[must_use]
    pub fn cached(&self, name: &str, password: &str, host: Option<IpAddr>) -> Option<Arc<Subject>> {
        let key = self.key(name, password, host);
        let mut cache = self.lock_cache();
        match cache.get(&key) {
            Some((at, subject)) if at.elapsed() < TTL => Some(Arc::clone(subject)),
            Some(_) => {
                cache.remove(&key);
                None
            }
            None => None,
        }
    }

    /// Checks `password` for the internal user `name` with bcrypt, which takes about a quarter of a second at 12
    /// rounds: call it off the async runtime. An unknown user takes as long as a wrong password.
    #[must_use]
    pub fn authenticate(
        &self,
        name: &str,
        password: &str,
        host: Option<IpAddr>,
    ) -> Option<Arc<Subject>> {
        let config = self.config();
        let user = Self::verify(&config, name, password)?;
        Some(self.admit(&config, (name, password), user, host))
    }

    /// The internal user `name` of `config`, if `password` is right. As slow as [`Self::authenticate`].
    #[must_use]
    pub fn verify(config: &SecurityConfig, name: &str, password: &str) -> Option<User> {
        let Some(internal) = config.internal_users.get(name) else {
            password::verify_decoy(password);
            return None;
        };
        password::verify(password, &internal.hash).then(|| User::internal(name, internal))
    }

    /// The subject of `user`, whom the name and password `credentials` signed in, remembered for [`Self::cached`].
    /// `config` is the configuration from before the password was checked.
    #[must_use]
    pub fn admit(
        &self,
        config: &Arc<SecurityConfig>,
        (name, password): (&str, &str),
        user: User,
        host: Option<IpAddr>,
    ) -> Arc<Subject> {
        let subject = Arc::new(self.subject(config, user, host));
        self.remember(config, self.key(name, password, host), &subject);
        subject
    }

    /// Caches `subject` under `key`, unless `config`, which its password was checked against, was replaced meanwhile:
    /// the password or the user may be gone from the new one.
    fn remember(&self, config: &Arc<SecurityConfig>, key: [u8; 32], subject: &Arc<Subject>) {
        let mut cache = self.lock_cache();
        // `replace` sets the configuration first and then empties the cache, which this lock holds back.
        if !Arc::ptr_eq(config, &self.config()) {
            return;
        }
        if cache.len() >= MAX_CACHED {
            cache.clear();
        }
        cache.insert(key, (Instant::now(), Arc::clone(subject)));
    }

    /// The subject for `user` under `config`, as a request from `host`.
    #[must_use]
    pub fn subject(&self, config: &SecurityConfig, user: User, host: Option<IpAddr>) -> Subject {
        let roles = user.mapped_roles(config, host);
        let privileges = Privileges::compile(config, roles, &user, &self.masking);
        Subject { user, privileges }
    }

    /// The subject of `user` with the roles `roles`, as another node of the cluster mapped them: what a node rebuilds
    /// from the identity a coordinating node sends with a shard search or a forwarded request.
    #[must_use]
    pub fn subject_of(&self, user: User, roles: BTreeSet<String>) -> Subject {
        let privileges = Privileges::compile(&self.config(), roles, &user, &self.masking);
        Subject { user, privileges }
    }

    /// The subject of a request signed in with the API key `token`: its user `token:<name>` and its own permissions,
    /// with the action groups in force.
    #[must_use]
    pub fn token_subject(&self, token: &ApiToken) -> Subject {
        let user = token.user();
        let privileges = Privileges::of_role(&self.config(), &token.role(), &user);
        Subject { user, privileges }
    }

    /// Each part is preceded by its length, so no two credentials share a key.
    fn key(&self, name: &str, password: &str, host: Option<IpAddr>) -> [u8; 32] {
        let host = host.map(|host| host.to_string()).unwrap_or_default();
        let mut input = self.salt.to_vec();
        for part in [host.as_bytes(), name.as_bytes(), password.as_bytes()] {
            input.extend_from_slice(&(part.len() as u64).to_le_bytes());
            input.extend_from_slice(part);
        }
        let mut key = [0_u8; 32];
        key.copy_from_slice(digest(&SHA256, &input).as_ref());
        key
    }

    fn lock_cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests;

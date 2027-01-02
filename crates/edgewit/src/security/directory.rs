//! The directories that users and their roles come from (ADR 0192), asked over LDAP when a user signs in. Who signed in
//! with a password is remembered with the internal users ([`edgewit_security::Security::cached`]); the roles of users
//! who came another way are remembered here.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use edgewit_security::{
    authc::{
        Authc, Ldap, Method,
        ldap::{Entry, Roles, Server, Users},
    },
    user::User,
};
use ldap3::{LdapConnAsync, LdapConnSettings, Scope, SearchEntry};
use rustls::ClientConfig;
use tokio::{sync::Semaphore, time::Instant};

use super::fetch::client_tls;

/// How long the roles of a user are used without asking again, as the plugin keeps its users
/// (`plugins.security.cache.ttl_minutes`).
const LONGEST: Duration = Duration::from_secs(60 * 60);

/// The most users whose roles are kept; past it the list starts over.
const MOST: usize = 10_000;

/// The most connections to one directory at once, whatever clients send.
const CONNECTIONS: usize = 16;

/// The longest wait for one answer when the configuration sets no limit.
const PATIENCE: Duration = Duration::from_secs(30);

/// A directory did not answer, or not with what was asked: nobody can say whether a password is right.
#[derive(Debug)]
pub struct Away(String);

impl<E: std::error::Error> From<E> for Away {
    fn from(err: E) -> Self {
        Self(err.to_string())
    }
}

/// The way to one directory.
struct Way {
    server: Server,
    tls: Option<Arc<ClientConfig>>,
    connections: Semaphore,
}

/// Where users sign in, by the name of the domain.
struct Domain {
    ldap: Ldap,
    way: Way,
}

/// Where roles come from.
struct Source {
    name: String,
    roles: Roles,
    way: Way,
    known: Mutex<HashMap<String, (Instant, Vec<String>)>>,
}

#[derive(Default)]
pub struct Directories {
    domains: HashMap<String, Domain>,
    sources: Vec<Source>,
}

impl Directories {
    /// The directories that `authc` names. None is asked yet.
    ///
    /// # Errors
    ///
    /// A certificate file that cannot be read.
    pub fn new(authc: &Authc) -> Result<Self, String> {
        let mut domains = HashMap::new();
        for domain in &authc.domains {
            if let Method::Ldap(ldap) = &domain.method {
                let way = Way::to(&ldap.server)
                    .map_err(|why| format!("config.yml: authc.{}: {why}", domain.name))?;
                let ldap = Ldap::clone(ldap);
                domains.insert(domain.name.clone(), Domain { ldap, way });
            }
        }
        let sources = authc.roles.iter().map(|(name, roles)| {
            Ok(Source {
                name: name.clone(),
                roles: roles.clone(),
                way: Way::to(&roles.server)
                    .map_err(|why| format!("config.yml: authz.{name}: {why}"))?,
                known: Mutex::default(),
            })
        });
        Ok(Self {
            domains,
            sources: sources.collect::<Result<_, String>>()?,
        })
    }

    /// Forgets the roles of every user, so that the directories are asked again.
    pub fn forget(&self) {
        for source in &self.sources {
            source.known().clear();
        }
    }

    /// The user `name` of the directory of `domain`, with its entry there, if `password` is right.
    ///
    /// # Errors
    ///
    /// The directory does not answer.
    pub async fn sign_in(
        &self,
        domain: &str,
        name: &str,
        password: &str,
    ) -> Result<Option<(User, Entry)>, Away> {
        // A directory takes a name without a password for nobody in particular, and says yes (RFC 4513 §5.1.2).
        if password.is_empty() {
            return Ok(None);
        }
        let Some(Domain { ldap, way }) = self.domains.get(domain) else {
            return Ok(None);
        };
        let is_right = async |directory: &mut Directory, entry: &Entry| {
            directory.takes(&entry.dn, password).await
        };
        let found = entry_of((ldap, way), name, is_right).await;
        let found = found.inspect_err(|Away(why)| {
            tracing::warn!("{domain}: the directory cannot sign users in: {why}");
        })?;
        Ok(found.map(|entry| (ldap.user(name, &entry), entry)))
    }

    /// The user `name` of the directory of `domain`, for somebody who may act as it; `None` too when the directory does
    /// not answer.
    pub async fn find(&self, domain: &str, name: &str) -> Option<User> {
        let Domain { ldap, way } = self.domains.get(domain)?;
        let found = entry_of((ldap, way), name, async |_, _| Ok(true)).await;
        let found = found.inspect_err(|Away(why)| {
            tracing::warn!("{domain}: the directory cannot say who {name:?} is: {why}");
        });
        found.ok()?.map(|entry| ldap.user(name, &entry))
    }

    /// `user` with the roles that the directories give it. `entry` is its own, when a directory signed it in. A
    /// directory that does not answer gives none, as with the plugin.
    pub async fn with_roles(&self, mut user: User, entry: Option<Entry>) -> User {
        for source in &self.sources {
            let dn = entry.as_ref().map(|entry| entry.dn.as_str());
            if source.roles.skips(&user.name) || dn.is_some_and(|dn| source.roles.skips(dn)) {
                continue;
            }
            match source.roles(&user.name, entry.as_ref()).await {
                Ok(roles) => {
                    for role in roles {
                        if !user.backend_roles.contains(&role) {
                            user.backend_roles.push(role);
                        }
                    }
                }
                Err(Away(why)) => {
                    let (source, name) = (&source.name, &user.name);
                    tracing::warn!("{source}: the directory gives [{name}] no roles: {why}");
                }
            }
        }
        user
    }
}

impl Source {
    async fn roles(&self, name: &str, entry: Option<&Entry>) -> Result<Vec<String>, Away> {
        // Who signs in with a password is remembered elsewhere, and asks again only when that has passed.
        if entry.is_none()
            && let Some((at, roles)) = self.known().get(name)
            && at.elapsed() < LONGEST
        {
            return Ok(roles.clone());
        }
        let _permit = self.way.connections.acquire().await?;
        let mut directory = self.way.connect().await?;
        let found = match entry {
            Some(entry) => Some(entry.clone()),
            None => directory.user(&self.roles.users, name).await?,
        };
        let roles = match found {
            Some(entry) => directory.roles(&self.roles, name, &entry).await?,
            None => Vec::new(),
        };
        directory.leave().await;
        let mut known = self.known();
        if known.len() >= MOST {
            known.clear();
        }
        known.insert(name.to_owned(), (Instant::now(), roles.clone()));
        Ok(roles)
    }

    fn known(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Instant, Vec<String>)>> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Way {
    fn to(server: &Server) -> Result<Self, String> {
        let tls = server.tls.enable_ssl.then(|| client_tls(&server.tls));
        if tls.is_none() {
            tracing::warn!(
                "config.yml: passwords go to {} readable for everyone on the way: set enable_ssl or enable_start_tls",
                server.urls.join(" and ")
            );
        }
        Ok(Self {
            server: server.clone(),
            tls: tls.transpose()?.map(Arc::new),
            connections: Semaphore::new(CONNECTIONS),
        })
    }

    /// A connection to the first server that takes one, as the user who searches.
    async fn connect(&self) -> Result<Directory, Away> {
        let mut away = Away("no server".to_owned());
        for url in &self.server.urls {
            match self.connect_to(url).await {
                Ok(directory) => return Ok(directory),
                Err(Away(why)) => away = Away(format!("{url}: {why}")),
            }
        }
        Err(away)
    }

    async fn connect_to(&self, url: &str) -> Result<Directory, Away> {
        let server = &self.server;
        let mut settings = LdapConnSettings::new()
            .set_conn_timeout(server.connect_timeout)
            .set_starttls(server.start_tls);
        if let Some(tls) = &self.tls {
            settings = settings.set_config(Arc::clone(tls));
        }
        let (connection, handle) = LdapConnAsync::with_settings(settings, url).await?;
        ldap3::drive!(connection);
        let patience = server.response_timeout.unwrap_or(PATIENCE);
        let mut directory = Directory { handle, patience };
        if let Some((name, password)) = &server.bind
            && !directory.takes(name, password).await?
        {
            return Err(Away("it refuses bind_dn and its password".to_owned()));
        }
        Ok(directory)
    }
}

/// The entry of the user `name` in the directory that `way` leads to, if `is_right`.
async fn entry_of(
    (ldap, way): (&Ldap, &Way),
    name: &str,
    is_right: impl AsyncFnOnce(&mut Directory, &Entry) -> Result<bool, Away>,
) -> Result<Option<Entry>, Away> {
    let _permit = way.connections.acquire().await?;
    let mut directory = way.connect().await?;
    let Some(entry) = directory.user(&ldap.users, name).await? else {
        return Ok(None);
    };
    let is_right = is_right(&mut directory, &entry).await?;
    directory.leave().await;
    Ok(is_right.then_some(entry))
}

/// A connection to a directory.
struct Directory {
    handle: ldap3::Ldap,
    patience: Duration,
}

impl Directory {
    /// Whether `password` is that of `dn`; what is asked next is asked as this user.
    async fn takes(&mut self, dn: &str, password: &str) -> Result<bool, Away> {
        /// `invalidCredentials`, also what Active Directory says about a locked or an expired account.
        const WRONG: u32 = 49;
        let handle = self.handle.with_timeout(self.patience);
        let answer = handle.simple_bind(dn, password).await?;
        match answer.rc {
            0 => Ok(true),
            WRONG => Ok(false),
            _ => Err(Away(answer.to_string())),
        }
    }

    async fn search(
        &mut self,
        base: &str,
        scope: Scope,
        filter: &str,
        attributes: &[&str],
    ) -> Result<Vec<Entry>, Away> {
        let handle = self.handle.with_timeout(self.patience);
        let answer = handle.search(base, scope, filter, attributes).await?;
        let (found, _) = answer.success()?;
        let entries = found.into_iter().map(SearchEntry::construct);
        let entries = entries.filter(|entry| !entry.dn.is_empty());
        Ok(entries
            .map(|entry| Entry {
                dn: entry.dn,
                attributes: entry.attrs.into_iter().collect(),
            })
            .collect())
    }

    /// The entry of the user `name`; none when two have the name.
    async fn user(&mut self, users: &Users, name: &str) -> Result<Option<Entry>, Away> {
        let mut found = Vec::new();
        for place in &users.bases {
            let filter = place.filter(&[name]);
            // `+` asks for what the directory keeps by itself, such as `memberOf`.
            found.extend(
                self.search(&place.base, Scope::Subtree, &filter, &["*", "+"])
                    .await?,
            );
            if !users.all && !found.is_empty() {
                break;
            }
        }
        if found.len() > 1 {
            tracing::warn!("the directory has {} users called [{name}]", found.len());
            return Ok(None);
        }
        Ok(found.pop())
    }

    /// The names of the roles of the user of `entry`, called `name`.
    async fn roles(
        &mut self,
        roles: &Roles,
        name: &str,
        entry: &Entry,
    ) -> Result<Vec<String>, Away> {
        // `1.1` asks for no attribute.
        let wanted = [roles.name.as_deref().unwrap_or("1.1")];
        let (dns, named) = roles.named(entry);
        let mut found = Vec::new();
        for dn in dns {
            let role = match roles.name {
                Some(_) => {
                    self.search(&dn, Scope::Base, "(objectClass=*)", &wanted)
                        .await
                }
                None => Ok(Vec::new()),
            };
            // One that is gone keeps its DN as its name, when that is the name of roles.
            let role = role.ok().and_then(|mut role| role.pop());
            found.push(role.unwrap_or(Entry {
                dn,
                ..Entry::default()
            }));
        }
        let places = roles.places(name, entry);
        found.extend(self.holding(roles, &places, &wanted).await?);

        let mut seen: BTreeSet<String> = found.iter().map(|role| role.dn.clone()).collect();
        let mut level: Vec<String> = seen.iter().cloned().collect();
        for _ in 0..roles.depth {
            let mut next = Vec::new();
            for dn in level.iter().filter(|dn| roles.goes_on(dn)) {
                for role in self.holding(roles, &[dn, dn, ""], &wanted).await? {
                    if seen.insert(role.dn.clone()) {
                        next.push(role.dn.clone());
                        found.push(role);
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            level = next;
        }
        Ok(roles.names(&found, named))
    }

    /// The roles that hold the one that `places` name.
    async fn holding(
        &mut self,
        roles: &Roles,
        places: &[&str],
        wanted: &[&str],
    ) -> Result<Vec<Entry>, Away> {
        let mut found = Vec::new();
        for place in &roles.bases {
            let filter = place.filter(places);
            found.extend(
                self.search(&place.base, Scope::Subtree, &filter, wanted)
                    .await?,
            );
        }
        Ok(found)
    }

    /// Says goodbye, so that the directory does not wait for more.
    async fn leave(mut self) {
        let _ = self.handle.unbind().await;
    }
}

#[cfg(test)]
mod tests;

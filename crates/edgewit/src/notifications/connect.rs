//! The connections that messages and calls of models go through: to an address that was checked, over TLS that trusts
//! the system's authorities and those of `notifications.ca_file` or `ml.ca_file`.

use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};

use edgewit_core::ip;
use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::{TcpStream, lookup_host},
    time::timeout,
};
use tokio_rustls::{TlsConnector, client::TlsStream};

use super::limits;
use crate::{
    config::notifications::Notifications,
    contexts::limits::shown,
    tls::{certificates, provider},
};

/// The part of the configuration about notifications.
const NOTIFICATIONS: &str = "notifications";

/// How long the TLS handshake may take.
const PATIENCE: Duration = Duration::from_secs(5);

/// A connection, encrypted or not.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Stream for S {}

/// Why there is no connection.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The host is in a private network, where nothing may be sent.
    Private,
    /// The host is on the list of those that nothing is sent to, or on the link.
    Denied(String),
    /// Nobody knows the host.
    Unknown(String),
    /// Anything else.
    Other(String),
}

impl Failure {
    /// Why, for whoever may reach private networks.
    #[must_use]
    pub fn why(self) -> String {
        match self {
            Self::Private => "it is in a private network".to_owned(),
            Self::Denied(why) | Self::Unknown(why) | Self::Other(why) => why,
        }
    }
}

/// Something nothing is sent to.
#[derive(Debug, PartialEq, Eq)]
pub enum Denied {
    Host(String),
    /// The first and the last address of a network, as [`ip::encode`] writes them.
    Network(String, String),
}

impl Denied {
    /// What `entry` of a list names.
    #[must_use]
    pub fn of(entry: &str) -> Self {
        let address = ip::encode(entry).map(|address| (address.clone(), address));
        match ip::cidr(entry).or(address) {
            Some((first, last)) => Self::Network(first, last),
            None => Self::Host(entry.to_lowercase()),
        }
    }
}

/// Opens connections.
#[derive(Debug, Default)]
pub struct Connector {
    /// The part of the configuration that this is, as errors name it.
    section: &'static str,
    denied: Vec<Denied>,
    ca_file: Option<PathBuf>,
    /// Made when it is first needed: the system's authorities take memory that a node without channels can spare.
    tls: OnceLock<Result<Arc<ClientConfig>, String>>,
}

impl Connector {
    /// The connector `config` describes.
    ///
    /// # Errors
    ///
    /// The authorities cannot be read.
    pub fn new(config: &Notifications) -> Result<Self, String> {
        Self::of(
            NOTIFICATIONS,
            &config.host_deny_list,
            config.ca_file.as_ref(),
        )
    }

    /// The connector of the part `section` of the configuration, which denies `hosts` and trusts `ca_file` too.
    ///
    /// # Errors
    ///
    /// The authorities cannot be read.
    pub fn of(
        section: &'static str,
        hosts: &[String],
        ca_file: Option<&PathBuf>,
    ) -> Result<Self, String> {
        let connector = Self {
            section,
            denied: hosts.iter().map(|entry| Denied::of(entry)).collect(),
            ca_file: ca_file.cloned(),
            tls: OnceLock::new(),
        };
        if connector.ca_file.is_some() {
            connector.tls()?;
        }
        Ok(connector)
    }

    /// Connects to `host`, a name or an address.
    ///
    /// # Errors
    ///
    /// Why it cannot be reached, or that it may not be.
    pub async fn open(&self, host: &str, port: u16) -> Result<TcpStream, String> {
        let opened = self
            .open_within(host, port, limits::get().connection, true)
            .await;
        opened.map_err(Failure::why)
    }

    /// Connects to `host`, which has `patience` to take the connection, and may be in a private network when `private`
    /// says so.
    ///
    /// # Errors
    ///
    /// Why it cannot be reached, or that it may not be.
    pub async fn open_within(
        &self,
        host: &str,
        port: u16,
        patience: Duration,
        private: bool,
    ) -> Result<TcpStream, Failure> {
        let addresses = self.find(host, port, patience).await?;
        if !private && addresses.iter().any(|address| is_private(address.ip())) {
            return Err(Failure::Private);
        }
        let mut why = "it has no address".to_owned();
        for address in addresses {
            why = match timeout(patience, TcpStream::connect(address)).await {
                Ok(Ok(stream)) => return Ok(stream),
                Ok(Err(err)) => err.to_string(),
                Err(_) => format!("no answer within {}", shown(patience)),
            };
        }
        Err(Failure::Other(format!(
            "Connect to {host}:{port} failed: {why}"
        )))
    }

    /// The addresses of `host`, a name or an address, to all of which something may be sent.
    ///
    /// # Errors
    ///
    /// It is denied, or nobody knows it within `patience`.
    pub async fn find(
        &self,
        host: &str,
        port: u16,
        patience: Duration,
    ) -> Result<Vec<SocketAddr>, Failure> {
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let name = bare.trim_end_matches('.').to_lowercase();
        let name = Denied::Host(name);
        // The settings are about notifications alone.
        let limits = (self.section == NOTIFICATIONS).then(limits::get);
        let settings = limits.as_ref().map_or(&[][..], |limits| &limits.denied);
        if self.denied.contains(&name) {
            return Err(Failure::Denied(self.refused(host)));
        }
        if settings.contains(&name) {
            return Err(Failure::Denied(refused_by_setting(host)));
        }
        let found = timeout(patience, lookup_host((bare, port))).await;
        let addresses: Vec<SocketAddr> = match found {
            Ok(Ok(found)) => found.collect(),
            Ok(Err(_)) => {
                return Err(Failure::Unknown(format!(
                    "{host}: Name or service not known"
                )));
            }
            Err(_) => {
                return Err(Failure::Unknown(format!(
                    "{host}: the name was not found in time"
                )));
            }
        };
        // The one that is checked is the one that is used, so the name cannot point elsewhere in between.
        if addresses.iter().any(|address| self.denies(address.ip())) {
            return Err(Failure::Denied(self.refused(host)));
        }
        if addresses
            .iter()
            .any(|address| among(settings, address.ip()))
        {
            return Err(Failure::Denied(refused_by_setting(host)));
        }
        Ok(addresses)
    }

    /// Whether nothing is sent to `address`: it is on the list, or on the link, where a cloud keeps the credentials of
    /// its machines.
    fn denies(&self, address: IpAddr) -> bool {
        let is_on_link = match address.to_canonical() {
            IpAddr::V4(address) => address.is_link_local(),
            IpAddr::V6(address) => address.is_unicast_link_local(),
        };
        is_on_link || among(&self.denied, address)
    }

    /// `stream` to `host`, encrypted.
    ///
    /// # Errors
    ///
    /// The server's certificate is not trusted, or the handshake fails.
    pub async fn encrypt(
        &self,
        host: &str,
        stream: TcpStream,
    ) -> Result<TlsStream<TcpStream>, String> {
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let name = ServerName::try_from(bare.to_owned()).map_err(|err| format!("{host}: {err}"))?;
        let connector = TlsConnector::from(self.tls()?);
        timeout(PATIENCE, connector.connect(name, stream))
            .await
            .map_err(|_| format!("{host}: the TLS handshake took too long"))?
            .map_err(|err| format!("{host}: {err}"))
    }

    fn tls(&self) -> Result<Arc<ClientConfig>, String> {
        self.tls
            .get_or_init(|| {
                let mut roots = RootCertStore::empty();
                roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
                if let Some(file) = &self.ca_file {
                    let setting = format!("{}.ca_file", self.section);
                    for cert in certificates(file, &setting)? {
                        roots
                            .add(cert)
                            .map_err(|err| format!("{setting} {}: {err}", file.display()))?;
                    }
                }
                let config = ClientConfig::builder_with_provider(provider())
                    .with_safe_default_protocol_versions()
                    .map_err(|err| err.to_string())?
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                Ok(Arc::new(config))
            })
            .clone()
    }

    fn refused(&self, host: &str) -> String {
        format!("{host} is denied: see {}.host_deny_list", self.section)
    }
}

/// Whether `denied` names `address`. That of no machine, `0.0.0.0` or `::`, leads to this one, so it is taken for that.
fn among(denied: &[Denied], address: IpAddr) -> bool {
    let address = match address.to_canonical() {
        IpAddr::V4(address) if address.is_unspecified() => Ipv4Addr::LOCALHOST.into(),
        IpAddr::V6(address) if address.is_unspecified() => Ipv6Addr::LOCALHOST.into(),
        address => address,
    };
    let Some(written) = ip::encode(&address.to_string()) else {
        return false;
    };
    denied.iter().any(|denied| match denied {
        Denied::Network(first, last) => (first..=last).contains(&&written),
        Denied::Host(_) => false,
    })
}

fn refused_by_setting(host: &str) -> String {
    format!("{host} is denied: see {}", limits::DENIED)
}

/// Whether `address` is this machine or in a network that the internet does not reach.
fn is_private(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(address) => {
            let [first, second, ..] = address.octets();
            // Between a provider and its customers: 100.64.0.0/10.
            let is_shared = first == 100 && second & 0xc0 == 64;
            address.is_private()
                || address.is_loopback()
                || address.is_link_local()
                || address.is_unspecified()
                || is_shared
        }
        IpAddr::V6(address) => {
            address.is_loopback()
                || address.is_unspecified()
                || address.is_unique_local()
                || address.is_unicast_link_local()
        }
    }
}

#[cfg(test)]
mod tests;

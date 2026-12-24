//! The connections that messages go through: to an address that was checked, over TLS that trusts the system's
//! authorities and those of `notifications.ca_file`.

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

use crate::{
    config::notifications::Notifications,
    tls::{certificates, provider},
};

/// How long a server has to take a connection, as in the plugin.
const PATIENCE: Duration = Duration::from_secs(5);

/// A connection, encrypted or not.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}

impl<S: AsyncRead + AsyncWrite + Unpin + Send> Stream for S {}

/// Something nothing is sent to.
#[derive(Debug, PartialEq, Eq)]
enum Denied {
    Host(String),
    /// The first and the last address of a network, as [`ip::encode`] writes them.
    Network(String, String),
}

impl Denied {
    fn of(entry: &str) -> Self {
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
        let connector = Self {
            denied: config
                .host_deny_list
                .iter()
                .map(|entry| Denied::of(entry))
                .collect(),
            ca_file: config.ca_file.clone(),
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
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let name = bare.trim_end_matches('.').to_lowercase();
        if self.denied.contains(&Denied::Host(name)) {
            return Err(refused(host));
        }
        let found = timeout(PATIENCE, lookup_host((bare, port))).await;
        let addresses: Vec<SocketAddr> = match found {
            Ok(Ok(found)) => found.collect(),
            Ok(Err(_)) => return Err(format!("{host}: Name or service not known")),
            Err(_) => return Err(format!("{host}: the name was not found in time")),
        };
        // The one that is checked is the one that is used, so the name cannot point elsewhere in between.
        if addresses.iter().any(|address| self.denies(address.ip())) {
            return Err(refused(host));
        }
        let mut why = "it has no address".to_owned();
        for address in addresses {
            why = match timeout(PATIENCE, TcpStream::connect(address)).await {
                Ok(Ok(stream)) => return Ok(stream),
                Ok(Err(err)) => err.to_string(),
                Err(_) => format!("no answer within {} seconds", PATIENCE.as_secs()),
            };
        }
        Err(format!("Connect to {host}:{port} failed: {why}"))
    }

    /// Whether nothing is sent to `address`: it is on the list, or on the link, where a cloud keeps the credentials of
    /// its machines. The address of no machine, `0.0.0.0` or `::`, leads to this one, so it is taken for that.
    fn denies(&self, address: IpAddr) -> bool {
        let address = match address.to_canonical() {
            IpAddr::V4(address) if address.is_unspecified() => {
                return self.denies(Ipv4Addr::LOCALHOST.into());
            }
            IpAddr::V6(address) if address.is_unspecified() => {
                return self.denies(Ipv6Addr::LOCALHOST.into());
            }
            address => address,
        };
        let link = match address {
            IpAddr::V4(address) => address.is_link_local(),
            IpAddr::V6(address) => address.is_unicast_link_local(),
        };
        let written = ip::encode(&address.to_string());
        link || self.denied.iter().any(|denied| match denied {
            Denied::Network(first, last) => written
                .as_ref()
                .is_some_and(|written| (first..=last).contains(&written)),
            Denied::Host(_) => false,
        })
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
                    let setting = "notifications.ca_file";
                    for cert in certificates(file, setting)? {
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
}

fn refused(host: &str) -> String {
    format!("{host} is denied: see notifications.host_deny_list")
}

#[cfg(test)]
mod tests;

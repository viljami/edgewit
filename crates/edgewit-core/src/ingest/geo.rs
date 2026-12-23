//! The `MaxMind` databases of the `geoip` processor (ADR 0154): `.mmdb` files that the operator puts into a directory.
//! They are mapped into memory, so a database costs the pages that lookups touch.
//! <https://maxmind.github.io/MaxMind-DB/>

use std::{
    ffi::OsStr,
    fmt,
    net::{IpAddr, Ipv6Addr},
    path::{Path, PathBuf},
};

use maxminddb::{MaxMindDbError, Reader};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tantivy::directory::{Directory, MmapDirectory, OwnedBytes};

use crate::error::IndexError;

/// The directory of the databases under `data_dir`, unless `ingest.geoip.database_path` names another.
pub const DIR: &str = "ingest-geoip";

/// Where the databases are.
#[derive(Debug, Clone, Default)]
pub struct Databases {
    /// `None` has no databases, for tests.
    dir: Option<PathBuf>,
}

impl Databases {
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: Some(dir.to_owned()),
        }
    }

    /// The database in the file `name`, `None` when there is no such file.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a file that cannot be read, or that is no database of a known type.
    pub fn open(&self, name: &str) -> Result<Option<Database>, IndexError> {
        let path = Path::new(name);
        let Some(dir) = &self.dir else {
            return Ok(None);
        };
        // Only files of the directory itself: a name with a directory in it is no file name.
        if path.file_name() != Some(OsStr::new(name))
            || path.extension() != Some(OsStr::new("mmdb"))
            || !dir.join(path).is_file()
        {
            return Ok(None);
        }
        let unread = |reason: String| {
            IndexError::illegal_argument(format!(
                "cannot read the database file [{name}]: {reason}"
            ))
        };
        let bytes = MmapDirectory::open(dir)
            .map_err(|err| err.to_string())
            .and_then(|dir| dir.open_read(path).map_err(|err| err.to_string()))
            .and_then(|file| file.read_bytes().map_err(|err| err.to_string()))
            .map_err(unread)?;
        let reader = Reader::from_source(bytes).map_err(|err| unread(err.to_string()))?;
        let known = &reader.metadata().database_type;
        let kind = Kind::of(known).ok_or_else(|| {
            IndexError::illegal_argument(format!("Unsupported database type [{known}]"))
        })?;
        Ok(Some(Database { reader, kind }))
    }
}

/// What a database knows about an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    City,
    Country,
    Asn,
}

impl Kind {
    /// The kind of the `database_type` of a file, by its end as OpenSearch tells it.
    fn of(database_type: &str) -> Option<Self> {
        [
            ("-City", Self::City),
            ("-Country", Self::Country),
            ("-ASN", Self::Asn),
        ]
        .into_iter()
        .find_map(|(end, kind)| database_type.ends_with(end).then_some(kind))
    }

    /// The properties such a database has, in OpenSearch's order.
    #[must_use]
    pub fn properties(self) -> &'static [&'static str] {
        match self {
            Self::City => &[
                "IP",
                "COUNTRY_ISO_CODE",
                "COUNTRY_NAME",
                "CONTINENT_NAME",
                "REGION_ISO_CODE",
                "REGION_NAME",
                "CITY_NAME",
                "TIMEZONE",
                "LOCATION",
            ],
            Self::Country => &["IP", "COUNTRY_ISO_CODE", "COUNTRY_NAME", "CONTINENT_NAME"],
            Self::Asn => &["IP", "ASN", "ORGANIZATION_NAME", "NETWORK"],
        }
    }

    /// The properties a processor writes when it names none.
    #[must_use]
    pub fn defaults(self) -> &'static [&'static str] {
        match self {
            Self::City => &[
                "CONTINENT_NAME",
                "COUNTRY_NAME",
                "COUNTRY_ISO_CODE",
                "REGION_ISO_CODE",
                "REGION_NAME",
                "CITY_NAME",
                "LOCATION",
            ],
            Self::Country => &["CONTINENT_NAME", "COUNTRY_NAME", "COUNTRY_ISO_CODE"],
            Self::Asn => self.properties(),
        }
    }
}

/// An open database.
pub struct Database {
    reader: Reader<OwnedBytes>,
    kind: Kind,
}

impl fmt::Debug for Database {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Database")
            .field(&self.reader.metadata().database_type)
            .finish()
    }
}

/// The names of a place by language.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Names<'a> {
    #[serde(borrow)]
    en: Option<&'a str>,
}

/// A continent, country, region or city.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Place<'a> {
    iso_code: Option<&'a str>,
    #[serde(borrow)]
    names: Names<'a>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Location<'a> {
    latitude: Option<f64>,
    longitude: Option<f64>,
    time_zone: Option<&'a str>,
}

/// An entry of a city or a country database.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Geo<'a> {
    #[serde(borrow)]
    continent: Place<'a>,
    #[serde(borrow)]
    country: Place<'a>,
    /// From the largest to the smallest.
    #[serde(borrow)]
    subdivisions: Vec<Place<'a>>,
    #[serde(borrow)]
    city: Place<'a>,
    #[serde(borrow)]
    location: Location<'a>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Autonomous<'a> {
    autonomous_system_number: Option<u64>,
    autonomous_system_organization: Option<&'a str>,
}

impl Database {
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// What is known about `address`, by property in lower case; `None` for an address that is not in the database.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a damaged database.
    pub fn lookup(&self, address: IpAddr) -> Result<Option<Map<String, Value>>, IndexError> {
        self.fields(address)
            .map_err(|err| IndexError::illegal_argument(format!("the database is damaged: {err}")))
    }

    fn fields(&self, address: IpAddr) -> Result<Option<Map<String, Value>>, MaxMindDbError> {
        let found = self.reader.lookup(address)?;
        let mut out = Map::new();
        let mut put = |name: &str, value: Option<Value>| {
            if let Some(value) = value {
                out.insert(name.to_owned(), value);
            }
        };
        let text = |value: Option<&str>| value.map(Value::from);
        if self.kind == Kind::Asn {
            let Some(entry) = found.decode::<Autonomous<'_>>()? else {
                return Ok(None);
            };
            let network = found.network()?;
            put("asn", entry.autonomous_system_number.map(Value::from));
            put(
                "organization_name",
                text(entry.autonomous_system_organization),
            );
            let network = format!("{}/{}", java_text(network.ip()), network.prefix());
            put("network", Some(network.into()));
        } else {
            let Some(entry) = found.decode::<Geo<'_>>()? else {
                return Ok(None);
            };
            let country = entry.country.iso_code;
            put("country_iso_code", text(country));
            put("country_name", text(entry.country.names.en));
            put("continent_name", text(entry.continent.names.en));
            if let Some(region) = entry.subdivisions.last() {
                let codes = country.zip(region.iso_code);
                put(
                    "region_iso_code",
                    codes.map(|(country, region)| format!("{country}-{region}").into()),
                );
                put("region_name", text(region.names.en));
            }
            put("city_name", text(entry.city.names.en));
            put("timezone", text(entry.location.time_zone));
            let place = entry.location.latitude.zip(entry.location.longitude);
            put(
                "location",
                place.map(|(lat, lon)| json!({"lat": lat, "lon": lon})),
            );
        }
        put("ip", Some(address.to_string().into()));
        Ok(Some(out))
    }
}

/// `address` as Java's `getHostAddress` writes it: IPv6 without `::`.
fn java_text(address: IpAddr) -> String {
    match address {
        IpAddr::V4(address) => address.to_string(),
        IpAddr::V6(address) => Ipv6Addr::segments(&address)
            .map(|part| format!("{part:x}"))
            .join(":"),
    }
}

#[cfg(test)]
pub(super) mod tests;

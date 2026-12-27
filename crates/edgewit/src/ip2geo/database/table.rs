//! The table of a database: a line for each network, with the network first and then what is known of it.

use std::io::{BufRead, Read};

use csv::{ReaderBuilder, StringRecord, StringRecordsIntoIter};
use serde_json::{Map, Value};

use super::{Manifest, archive};

/// What is known of a network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The network, such as `192.0.2.0/24`.
    pub network: String,
    /// By the names of the fields, those without a value left out.
    pub known: Map<String, Value>,
}

/// A table that is read line by line.
pub struct Table<'a> {
    fields: Vec<String>,
    lines: StringRecordsIntoIter<Box<dyn Read + 'a>>,
}

impl<'a> Table<'a> {
    /// The table that `manifest` names, in the `archive` at its address.
    ///
    /// # Errors
    ///
    /// The archive cannot be read or does not have it, or it has no fields.
    pub fn open(archive: impl BufRead + 'a, manifest: &Manifest) -> Result<Self, String> {
        let Manifest { db_name, url, .. } = manifest;
        let file = archive::find(archive, db_name).map_err(|err| err.to_string())?;
        let file = file.ok_or_else(|| {
            format!("database file [{db_name}] does not exist in the zip file [{url}]")
        })?;
        let mut lines = ReaderBuilder::new()
            .has_headers(false)
            .flexible(true)
            .from_reader(file)
            .into_records();
        let header = lines.next().ok_or("geoip database is empty")?;
        let header = header.map_err(|err| err.to_string())?;
        if header.len() < 2 {
            return Err("geoip database should have at least two fields".to_owned());
        }
        let fields = header.iter().skip(1).map(str::to_owned).collect();
        Ok(Self { fields, lines })
    }

    /// The names of what is known of a network.
    #[must_use]
    pub fn fields(&self) -> &[String] {
        &self.fields
    }

    fn place(&self, line: &StringRecord) -> Result<Place, String> {
        let mut values = line.iter();
        let network = values.next().unwrap_or_default().to_owned();
        if line.len() != self.fields.len() + 1 {
            return Err(format!(
                "the line of [{network}] has {} fields instead of {}",
                line.len(),
                self.fields.len() + 1
            ));
        }
        let known = self.fields.iter().zip(values);
        let known = known.filter(|(_, value)| !value.trim().is_empty());
        Ok(Place {
            network,
            known: known
                .map(|(name, value)| (name.clone(), value.into()))
                .collect(),
        })
    }
}

impl Iterator for Table<'_> {
    type Item = Result<Place, String>;

    fn next(&mut self) -> Option<Self::Item> {
        let line = self.lines.next()?;
        Some(
            line.map_err(|err| err.to_string())
                .and_then(|line| self.place(&line)),
        )
    }
}

#[cfg(test)]
mod tests;

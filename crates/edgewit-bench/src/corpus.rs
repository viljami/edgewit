//! Where `compare`'s documents come from: the lines of the corpus file as they are, that corpus grown to any size, or
//! generated sensor readings.
//!
//! A grown corpus repeats the file's requests, statuses and sizes in their order, so words, lengths and frequencies stay
//! those of real logs. Two things change: timestamps rise evenly over the 88 days that the whole of `http_logs` covers,
//! and each pass over the file has other client addresses, for up to 256 times as many. Document `n` is always the same.

use std::{
    error::Error,
    fmt::Write as _,
    fs::File,
    io::{BufRead, BufReader, Lines},
    ops::Range,
    sync::Arc,
};

use serde_json::Value;

use crate::{compare::Options, sensors, target::Target};

/// 1998-04-30T00:00:00Z, the first day of `http_logs`, in seconds since the epoch.
const START: u64 = 893_894_400;
/// 88 days, to the end of 26 July 1998.
const SPAN: u64 = 88 * 86_400;

/// The corpus file, cut into what a grown document keeps.
#[derive(Debug)]
pub struct Sample {
    lines: Vec<Line>,
    /// The documents to grow to.
    total: u64,
}

#[derive(Debug)]
struct Line {
    /// The first three parts of the client's address, with the last dot.
    network: String,
    host: u8,
    /// Everything after the address, from the comma to the closing brace.
    rest: String,
}

impl Sample {
    /// # Errors
    ///
    /// A line that is not an `http_logs` document, or no lines at all.
    pub fn new(
        lines: impl Iterator<Item = std::io::Result<String>>,
        total: u64,
    ) -> Result<Self, Box<dyn Error>> {
        let mut parsed = Vec::new();
        for line in lines {
            let line = line?;
            if !line.trim().is_empty() {
                parsed
                    .push(Line::parse(&line).ok_or_else(|| format!("no http_logs line: {line}"))?);
            }
        }
        if parsed.is_empty() {
            return Err("the corpus has no documents to grow".into());
        }
        Ok(Self {
            lines: parsed,
            total,
        })
    }

    /// Document `n` of the grown corpus.
    #[must_use]
    pub fn document(&self, n: u64) -> String {
        let count = self.lines.len() as u64;
        let line = &self.lines[usize::try_from(n % count).unwrap_or(0)];
        let pass = u8::try_from(n / count % 256).unwrap_or(0);
        format!(
            "{{\"@timestamp\": {}, \"clientip\":\"{}{}\"{}",
            START + n * SPAN / self.total,
            line.network,
            line.host.wrapping_add(pass),
            line.rest
        )
    }
}

impl Line {
    fn parse(line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line).ok()?;
        let (network, host) = value["clientip"].as_str()?.rsplit_once('.')?;
        let mut rest = String::new();
        for field in ["request", "status", "size"] {
            if let Some(value) = value.get(field) {
                let _ = write!(rest, ", \"{field}\": {value}");
            }
        }
        rest.push('}');
        Some(Self {
            network: format!("{network}."),
            host: host.parse().ok()?,
            rest,
        })
    }
}

/// The documents still to load.
pub enum Source {
    File {
        lines: Lines<BufReader<File>>,
        left: u64,
    },
    Grown {
        sample: Arc<Sample>,
        left: Range<u64>,
    },
    Readings {
        left: Range<u64>,
    },
}

impl Source {
    /// # Errors
    ///
    /// A corpus file that cannot be read or grown.
    pub fn open(options: &Options) -> Result<Self, Box<dyn Error>> {
        if let Some(readings) = options.readings {
            return Ok(Self::Readings { left: 0..readings });
        }
        let lines = BufReader::new(File::open(&options.data)?).lines();
        let limit = options.docs.unwrap_or(u64::MAX);
        Ok(match options.grow_to {
            None => Self::File { lines, left: limit },
            Some(total) => Self::Grown {
                sample: Arc::new(Sample::new(lines, total)?),
                left: 0..total.min(limit),
            },
        })
    }

    /// The next `size` documents, fewer at the end, and none after it.
    ///
    /// # Errors
    ///
    /// A corpus file that cannot be read.
    pub fn next(&mut self, size: usize) -> std::io::Result<Option<Batch>> {
        let batch = match self {
            Self::File { lines, left } => {
                let mut batch = Vec::with_capacity(size);
                while batch.len() < size && *left > 0 {
                    let Some(line) = lines.next() else { break };
                    let line = line?;
                    if !line.trim().is_empty() {
                        batch.push(line);
                        *left -= 1;
                    }
                }
                Batch::Lines(batch)
            }
            Self::Grown { sample, left } => Batch::Grown(Arc::clone(sample), first(left, size)),
            Self::Readings { left } => Batch::Readings(first(left, size)),
        };
        Ok((batch.len() > 0).then_some(batch))
    }
}

/// Takes the first `size` numbers out of `left`.
fn first(left: &mut Range<u64>, size: usize) -> Range<u64> {
    let end = left.end.min(left.start + size as u64);
    let taken = left.start..end;
    left.start = end;
    taken
}

/// The documents of one `_bulk` request. Grown ones are written by the task that sends them, so many are at once.
pub enum Batch {
    Lines(Vec<String>),
    Grown(Arc<Sample>, Range<u64>),
    Readings(Range<u64>),
}

impl Batch {
    #[must_use]
    pub fn len(&self) -> u64 {
        match self {
            Self::Lines(lines) => lines.len() as u64,
            Self::Grown(_, range) | Self::Readings(range) => range.end - range.start,
        }
    }

    /// The documents as `target` indexes them.
    ///
    /// # Errors
    ///
    /// A line that `target`'s copy cannot parse.
    pub fn documents(self, target: &Target) -> Result<Vec<String>, String> {
        match self {
            Self::Lines(lines) => lines
                .into_iter()
                .map(|line| target.document(line))
                .collect(),
            Self::Grown(sample, range) => {
                range.map(|n| target.document(sample.document(n))).collect()
            }
            Self::Readings(range) => range
                .map(|n| target.document(sensors::document(n)))
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests;

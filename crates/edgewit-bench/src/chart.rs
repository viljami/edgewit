//! `bench/memory.csv` (`docs,rss_bytes,disk_bytes,arch`) and its Mermaid `xychart`s, one per architecture.

use std::{collections::BTreeMap, error::Error, fmt::Write};

const HEADER: &str = "docs,rss_bytes,disk_bytes,arch";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub docs: u64,
    pub rss_bytes: u64,
    pub disk_bytes: u64,
    pub arch: String,
}

/// This machine's architecture, named as Docker names it.
pub fn arch() -> String {
    match std::env::consts::ARCH {
        "x86_64" => "amd64".to_owned(),
        "aarch64" => "arm64".to_owned(),
        other => other.to_owned(),
    }
}

/// The rows of a CSV with [`HEADER`]; an empty text has none.
pub fn parse(csv: &str) -> Result<Vec<Row>, Box<dyn Error>> {
    let mut lines = csv.lines().filter(|line| !line.trim().is_empty());
    match lines.next() {
        None => return Ok(Vec::new()),
        Some(header) if header == HEADER => {}
        Some(header) => return Err(format!("expected the header {HEADER}, found {header}").into()),
    }
    lines
        .map(|line| {
            let fields: Vec<&str> = line.split(',').collect();
            let [docs, rss, disk, arch] = fields[..] else {
                return Err(format!("expected 4 fields: {line}").into());
            };
            Ok(Row {
                docs: docs.parse()?,
                rss_bytes: rss.parse()?,
                disk_bytes: disk.parse()?,
                arch: arch.to_owned(),
            })
        })
        .collect()
}

pub fn to_csv(rows: &[Row]) -> String {
    let mut csv = format!("{HEADER}\n");
    for row in rows {
        let _ = writeln!(
            csv,
            "{},{},{},{}",
            row.docs, row.rss_bytes, row.disk_bytes, row.arch
        );
    }
    csv
}

/// Markdown: per architecture, a Mermaid chart of RSS (MiB) against documents inserted, then a table with the
/// numbers and the disk use.
pub fn render(rows: &[Row]) -> String {
    let mut by_arch: BTreeMap<&str, Vec<&Row>> = BTreeMap::new();
    for row in rows {
        by_arch.entry(&row.arch).or_default().push(row);
    }
    let mut out = String::new();
    for (arch, rows) in by_arch {
        let join = |values: &mut dyn Iterator<Item = u64>| {
            values
                .map(|value| value.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let top = rows.iter().map(|row| mib(row.rss_bytes)).max().unwrap_or(0);
        let _ = write!(
            out,
            "### {arch}\n\n```mermaid\nxychart-beta\n    title \"Edgewit RSS by documents inserted ({arch})\"\n    \
             x-axis \"documents (thousands)\" [{}]\n    y-axis \"RSS (MiB)\" 0 --> {}\n    line [{}]\n```\n\n\
             | documents | RSS (MiB) | disk (MiB) |\n|---:|---:|---:|\n",
            join(&mut rows.iter().map(|row| row.docs / 1000)),
            (top + 1).next_multiple_of(50),
            join(&mut rows.iter().map(|row| mib(row.rss_bytes))),
        );
        for row in rows {
            let _ = writeln!(
                out,
                "| {} | {} | {} |",
                row.docs,
                mib(row.rss_bytes),
                mib(row.disk_bytes)
            );
        }
        out.push('\n');
    }
    out
}

/// Bytes in MiB, rounded up.
fn mib(bytes: u64) -> u64 {
    bytes.div_ceil(1 << 20)
}

#[cfg(test)]
mod tests;

//! What `compare` measured on each server, and the Markdown report that sets them side by side.

use std::{fmt::Write, time::Duration};

/// One search's measurements on one server.
#[derive(Debug, Clone, PartialEq)]
pub struct Timing {
    pub name: String,
    /// Round-trip latencies as the client saw them, sorted.
    pub latencies: Vec<Duration>,
    /// `hits.total` as `value` and `relation`, or the error type when the search failed.
    pub total: String,
}

impl Timing {
    /// The latency below which `percent` of the runs fall (nearest rank).
    #[must_use]
    pub fn percentile(&self, percent: u32) -> Duration {
        if self.latencies.is_empty() {
            return Duration::ZERO;
        }
        let count = self.latencies.len();
        let rank = (count * usize::try_from(percent).unwrap_or(100)).div_ceil(100);
        self.latencies[rank.clamp(1, count) - 1]
    }
}

/// Everything measured on one server.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Run {
    pub server: String,
    pub docs: u64,
    pub ingest: Duration,
    /// Resident memory (from the container's cgroup) and data size on disk after loading, when known.
    pub rss_after_ingest: Option<u64>,
    pub rss_after_searches: Option<u64>,
    pub disk_bytes: Option<u64>,
    pub timings: Vec<Timing>,
}

fn millis(duration: Duration) -> String {
    format!("{:.2}", duration.as_secs_f64() * 1000.0)
}

fn mib(bytes: Option<u64>) -> String {
    bytes.map_or_else(|| "–".to_owned(), |bytes| (bytes >> 20).to_string())
}

fn docs_per_second(run: &Run) -> String {
    let seconds = run.ingest.as_secs_f64();
    if seconds > 0.0 {
        let docs = run.docs.to_string().parse::<f64>().unwrap_or(0.0);
        format!("{:.0}", docs / seconds)
    } else {
        "–".to_owned()
    }
}

/// `b / a` as `1.23×`: how many times faster `a` is than `b`.
fn ratio(a: Duration, b: Duration) -> String {
    if a.is_zero() {
        return "–".to_owned();
    }
    format!("{:.2}×", b.as_secs_f64() / a.as_secs_f64())
}

/// The Markdown report: ingest and resources per server, then each search's p50 and p90 latency side by side,
/// with how many times faster the first server is, and whether the hit totals agree.
#[must_use]
pub fn markdown(runs: &[Run]) -> String {
    let mut out = String::from(
        "## Ingest and resources\n\n| server | docs | ingest s | docs/s | RSS after ingest MiB | RSS after searches MiB | disk MiB |\n|---|---:|---:|---:|---:|---:|---:|\n",
    );
    for run in runs {
        let _ = writeln!(
            out,
            "| {} | {} | {:.1} | {} | {} | {} | {} |",
            run.server,
            run.docs,
            run.ingest.as_secs_f64(),
            docs_per_second(run),
            mib(run.rss_after_ingest),
            mib(run.rss_after_searches),
            mib(run.disk_bytes)
        );
    }
    let [first, rest @ ..] = runs else {
        return out;
    };
    let _ = write!(out, "\n## Search latency (ms, one client)\n\n| search |");
    for run in runs {
        let _ = write!(out, " {0} p50 | {0} p90 |", run.server);
    }
    for run in rest {
        let _ = write!(out, " {} faster than {} (p50) |", first.server, run.server);
    }
    out.push_str(" hits.total agree |\n|---|");
    for _ in runs {
        out.push_str("---:|---:|");
    }
    for _ in rest {
        out.push_str("---:|");
    }
    out.push_str("---|\n");
    for (index, timing) in first.timings.iter().enumerate() {
        let _ = write!(out, "| {} |", timing.name);
        for run in runs {
            match run.timings.get(index) {
                Some(other) => {
                    let _ = write!(
                        out,
                        " {} | {} |",
                        millis(other.percentile(50)),
                        millis(other.percentile(90))
                    );
                }
                None => out.push_str(" – | – |"),
            }
        }
        for run in rest {
            let other = run
                .timings
                .get(index)
                .map_or(Duration::ZERO, |other| other.percentile(50));
            let _ = write!(out, " {} |", ratio(timing.percentile(50), other));
        }
        let agree = rest.iter().all(|run| {
            run.timings
                .get(index)
                .is_some_and(|other| other.total == timing.total)
        });
        let _ = writeln!(
            out,
            " {} |",
            if agree {
                "yes".to_owned()
            } else {
                totals(runs, index)
            }
        );
    }
    out
}

/// The differing totals, server by server.
fn totals(runs: &[Run], index: usize) -> String {
    runs.iter()
        .map(|run| {
            let total = run
                .timings
                .get(index)
                .map_or("–", |timing| timing.total.as_str());
            format!("{}: {total}", run.server)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests;

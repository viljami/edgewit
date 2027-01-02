//! What `compare` measured as `server,measure,value` lines, and one report of the medians of several such runs.

use std::{
    collections::BTreeMap,
    fmt::{Display, Write},
    time::Duration,
};

use crate::report::{self, Load, Run, Timing};

/// The line every file starts with.
const HEADER: &str = "server,measure,value";

/// The lines of `runs`. What was not measured has none.
#[must_use]
pub fn csv(runs: &[Run]) -> String {
    let mut out = format!("{HEADER}\n");
    for run in runs {
        let mut add = |measure: &str, value: &dyn Display| {
            let _ = writeln!(out, "{},{measure},{value}", run.server);
        };
        add("docs", &run.docs);
        add("ingest s", &run.ingest.as_secs_f64());
        for (measure, bytes) in [
            ("rss idle", run.rss_idle),
            ("rss after ingest", run.rss_after_ingest),
            ("rss after searches", run.rss_after_searches),
            ("disk", run.disk_bytes),
        ] {
            if let Some(bytes) = bytes {
                add(measure, &bytes);
            }
        }
        if let Some(start) = run.start {
            add("start s", &start.as_secs_f64());
        }
        for timing in &run.timings {
            let name = &timing.name;
            add(&format!("search {name} total"), &timing.total);
            for percent in [50, 90] {
                let seconds = timing.percentile(percent).as_secs_f64();
                add(&format!("search {name} p{percent}"), &seconds);
            }
        }
        for load in &run.loads {
            let clients = load.clients;
            add(&format!("load {clients} rate"), &load.throughput());
            add(&format!("load {clients} errors"), &load.errors);
            for percent in [50, 99] {
                let seconds = load.percentile(percent).as_secs_f64();
                add(&format!("load {clients} p{percent}"), &seconds);
            }
        }
    }
    out
}

/// What each round measured on one server.
#[derive(Default)]
struct Rounds<'a> {
    /// The values of each measure, one for each round that has it.
    values: BTreeMap<&'a str, Vec<&'a str>>,
    /// The searches and the client counts, in the order they ran.
    searches: Vec<&'a str>,
    clients: Vec<&'a str>,
}

impl Rounds<'_> {
    /// The values of `measure` as numbers.
    fn numbers(&self, measure: &str) -> Vec<f64> {
        let values = self.values.get(measure).into_iter().flatten();
        values.filter_map(|value| value.parse().ok()).collect()
    }

    /// The middle one of `measure`, the lower of two.
    fn median(&self, measure: &str) -> Option<f64> {
        let mut numbers = self.numbers(measure);
        numbers.sort_by(f64::total_cmp);
        numbers.get(numbers.len().checked_sub(1)? / 2).copied()
    }

    fn whole(&self, measure: &str) -> Option<u64> {
        format!("{:.0}", self.median(measure)?).parse().ok()
    }

    fn time(&self, measure: &str) -> Option<Duration> {
        Duration::try_from_secs_f64(self.median(measure)?).ok()
    }

    /// Two latencies that stand for all: the lower is every percentile to the 50th, and the higher those above.
    fn latencies(&self, of: &str, high: u32) -> Vec<Duration> {
        let places = [50, high].map(|percent| self.time(&format!("{of} p{percent}")));
        places.into_iter().flatten().collect()
    }

    /// The medians, as if they were one run.
    fn run(&self, server: &str) -> Run {
        let timing = |name: &&str| Timing {
            name: (*name).to_owned(),
            latencies: self.latencies(&format!("search {name}"), 90),
            total: self.values[format!("search {name} total").as_str()][0].to_owned(),
        };
        let load = |clients: &&str| {
            let latencies = self.latencies(&format!("load {clients}"), 99);
            let rate = self.median(&format!("load {clients} rate"))?;
            Some(Load {
                clients: clients.parse().ok()?,
                // So that as many requests in this time are the median rate.
                elapsed: Duration::try_from_secs_f64(2.0 / rate).ok()?,
                latencies,
                errors: self.whole(&format!("load {clients} errors"))?,
            })
        };
        Run {
            server: server.to_owned(),
            docs: self.whole("docs").unwrap_or_default(),
            ingest: self.time("ingest s").unwrap_or_default(),
            rss_idle: self.whole("rss idle"),
            rss_after_ingest: self.whole("rss after ingest"),
            rss_after_searches: self.whole("rss after searches"),
            disk_bytes: self.whole("disk"),
            start: self.time("start s"),
            timings: self.searches.iter().map(timing).collect(),
            loads: self.clients.iter().filter_map(load).collect(),
        }
    }
}

/// The report of the medians of `files`, each a [`csv`], and the p50 of each search in each round.
///
/// # Errors
///
/// A line that is not one of [`csv`].
pub fn markdown(files: &[String]) -> Result<String, String> {
    let mut servers: Vec<(&str, Rounds<'_>)> = Vec::new();
    for line in files.iter().flat_map(|file| file.lines()) {
        if line == HEADER {
            continue;
        }
        let mut parts = line.splitn(3, ',');
        let (Some(server), Some(measure), Some(value)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("not a line of a comparison: {line}"));
        };
        let at = servers.iter().position(|(name, _)| *name == server);
        let at = at.unwrap_or_else(|| {
            servers.push((server, Rounds::default()));
            servers.len() - 1
        });
        let rounds = &mut servers[at].1;
        let search = measure
            .strip_prefix("search ")
            .and_then(|rest| rest.strip_suffix(" total"));
        let clients = measure
            .strip_prefix("load ")
            .and_then(|rest| rest.strip_suffix(" rate"));
        for (list, name) in [
            (&mut rounds.searches, search),
            (&mut rounds.clients, clients),
        ] {
            list.extend(name.filter(|name| !list.contains(name)));
        }
        rounds.values.entry(measure).or_default().push(value);
    }
    let runs: Vec<Run> = servers
        .iter()
        .map(|(server, rounds)| rounds.run(server))
        .collect();
    let mut out = report::markdown(&runs);
    each_round(&mut out, &servers);
    Ok(out)
}

/// The p50 of every search in every round.
fn each_round(out: &mut String, servers: &[(&str, Rounds<'_>)]) {
    let Some((_, first)) = servers.first() else {
        return;
    };
    out.push_str("\n## Each round\n\np50 of each search in each round (ms):\n\n| search |");
    for (server, _) in servers {
        let _ = write!(out, " {server} |");
    }
    let _ = writeln!(out, "\n|---|{}", "---|".repeat(servers.len()));
    for search in &first.searches {
        let _ = write!(out, "| {search} |");
        for (_, rounds) in servers {
            let times = rounds.numbers(&format!("search {search} p50"));
            let times: Vec<String> = times
                .iter()
                .map(|time| format!("{:.2}", time * 1000.0))
                .collect();
            let _ = write!(out, " {} |", times.join(" / "));
        }
        out.push('\n');
    }
}

#[cfg(test)]
mod tests;

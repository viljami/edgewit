//! Prometheus' text exposition format, version 0.0.4: each family's `# HELP` and `# TYPE` lines, then its samples.
//! <https://prometheus.io/docs/instrumenting/exposition_formats/>

use std::{collections::HashMap, fmt::Write};

/// Gauges, in the order their families first appear, every name under one prefix.
pub struct Exposition {
    prefix: String,
    families: Vec<Family>,
    index: HashMap<String, usize>,
}

struct Family {
    name: String,
    help: String,
    samples: Vec<(String, f64)>,
}

impl Exposition {
    #[must_use]
    pub fn new(prefix: &str) -> Self {
        Self {
            prefix: prefix.to_owned(),
            families: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// Adds one sample of the gauge `name` (after the prefix), with its labels in order.
    pub fn gauge(&mut self, name: &str, help: &str, labels: &[(&str, &str)], value: f64) {
        let at = *self.index.entry(name.to_owned()).or_insert_with(|| {
            self.families.push(Family {
                name: format!("{}{name}", self.prefix),
                help: help.to_owned(),
                samples: Vec::new(),
            });
            self.families.len() - 1
        });
        let labels = labels
            .iter()
            .map(|(name, value)| format!("{name}=\"{}\"", escape(value)))
            .collect::<Vec<_>>()
            .join(",");
        self.families[at].samples.push((labels, value));
    }

    /// The text of every family.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        for family in &self.families {
            let name = &family.name;
            let help = family.help.replace('\\', "\\\\").replace('\n', "\\n");
            let _ = writeln!(out, "# HELP {name} {help}\n# TYPE {name} gauge");
            for (labels, value) in &family.samples {
                let _ = writeln!(out, "{name}{{{labels}}} {}", number(*value));
            }
        }
        out
    }
}

/// A label value with `\`, `"` and line feeds escaped.
fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

/// A sample value as Prometheus' Java client writes it: `1.0`, `0.25`, `+Inf`, `-Inf`, `NaN`.
fn number(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value.is_infinite() {
        if value > 0.0 { "+Inf" } else { "-Inf" }.to_owned()
    } else {
        format!("{value:?}")
    }
}

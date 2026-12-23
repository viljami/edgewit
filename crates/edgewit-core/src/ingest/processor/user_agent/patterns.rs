//! What a user agent string says about the browser, the operating system and the device: the lists of regular
//! expressions of ua-parser's `uap-core` as OpenSearch 3.10.1 ships them, read as its `UserAgentParser` reads them.
//! The first expression of a list that matches decides.
//! <https://github.com/ua-parser/uap-core>

use std::sync::{LazyLock, OnceLock};

use regex_automata::{
    Input, MatchKind, PatternSet,
    meta::{Config, Regex},
    nfa::thompson::WhichCaptures,
};

use crate::java_regex;

/// A name and up to four parts of a version, such as `Chrome`, `33`, `0`, `1750` and `149`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub version: [Option<String>; 4],
}

impl Named {
    /// The parts with dots between them, up to the first that is missing.
    pub fn version(&self) -> Option<String> {
        let parts: Vec<&str> = self.version.iter().map_while(Option::as_deref).collect();
        (!parts.is_empty()).then(|| parts.join("."))
    }
}

/// What a user agent string says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub browser: Option<Named>,
    pub system: Option<Named>,
    pub device: Option<Named>,
}

static LISTS: LazyLock<Lists> = LazyLock::new(|| Lists::read(include_str!("regexes.yml")));

impl Agent {
    #[must_use]
    pub fn of(text: &str) -> Self {
        Self {
            browser: LISTS.browsers.first(text),
            system: LISTS.systems.first(text),
            device: LISTS.devices.first(text),
        }
    }
}

struct Lists {
    browsers: List,
    systems: List,
    devices: List,
}

/// The expressions of a list: one automaton that says which of them match, and each on its own for its groups.
struct List {
    any: Regex,
    patterns: Vec<Pattern>,
}

/// One entry: an expression, and texts to use instead of its groups.
#[derive(Default)]
struct Pattern {
    source: String,
    ignore_case: bool,
    compiled: OnceLock<Regex>,
    name: Option<String>,
    version: [Option<String>; 4],
}

impl Lists {
    /// Reads the file's lines: a list's name, and in it `- regex: '…'` followed by the fields of that entry.
    fn read(yaml: &str) -> Self {
        let mut lists: [Vec<Pattern>; 3] = Default::default();
        let mut at = 0;
        for line in yaml.lines().map(str::trim) {
            if let Some(source) = line.strip_prefix("- regex: ") {
                lists[at].push(Pattern {
                    source: unquoted(source),
                    ..Pattern::default()
                });
                continue;
            }
            match line {
                "user_agent_parsers:" => at = 0,
                "os_parsers:" => at = 1,
                "device_parsers:" => at = 2,
                _ => {
                    if let (Some(pattern), Some((key, value))) =
                        (lists[at].last_mut(), line.split_once(": "))
                    {
                        pattern.set(key, unquoted(value));
                    }
                }
            }
        }
        let [browsers, systems, devices] = lists.map(List::new);
        Self {
            browsers,
            systems,
            devices,
        }
    }
}

/// The text of a YAML string in single quotes.
fn unquoted(text: &str) -> String {
    text.trim_matches('\'').replace("''", "'")
}

impl Pattern {
    fn set(&mut self, key: &str, value: String) {
        match key {
            "regex_flag" => self.ignore_case = value == "i",
            "family_replacement" | "os_replacement" | "device_replacement" => {
                self.name = Some(value);
            }
            "v1_replacement" | "os_v1_replacement" => self.version[0] = Some(value),
            "v2_replacement" | "os_v2_replacement" => self.version[1] = Some(value),
            "v3_replacement" | "os_v3_replacement" => self.version[2] = Some(value),
            _ => {}
        }
    }

    /// The expression in the syntax of `regex-automata`.
    fn native(&self) -> String {
        java_regex::plain(&self.source, self.ignore_case)
            .unwrap_or_else(|err| unreachable!("uap-core's expressions are plain: {err:?}"))
    }

    /// What the groups say about `text`: the name in the first, the version in those after it, unless the entry has
    /// texts of its own. In its name OpenSearch replaces only the first `$1`; `$2` stays as it is.
    fn read(&self, text: &str) -> Option<Named> {
        let regex = self
            .compiled
            .get_or_init(|| compile(&[self.native()], Regex::config().hybrid(false)));
        let mut groups = regex.create_captures();
        // The expression's own pool would keep the space of every expression that ever matched.
        regex.search_captures_with(&mut regex.create_cache(), &Input::new(text), &mut groups);
        let group = |at| {
            groups
                .get_group(at)
                .map(|span| text[span.range()].to_owned())
        };
        let name = match (&self.name, group(1)) {
            (Some(name), Some(first)) => name.replacen("$1", &first, 1),
            (Some(name), None) => name.clone(),
            (None, first) => first?,
        };
        let mut version = self.version.clone();
        for (at, part) in version.iter_mut().enumerate() {
            if part.is_none() {
                *part = group(at + 2);
            }
        }
        Some(Named { name, version })
    }
}

fn compile(sources: &[String], config: Config) -> Regex {
    Regex::builder()
        .configure(config.nfa_size_limit(None))
        .build_many(sources)
        .unwrap_or_else(|err| unreachable!("the expressions compile: {err}"))
}

impl List {
    fn new(patterns: Vec<Pattern>) -> Self {
        let sources: Vec<String> = patterns.iter().map(Pattern::native).collect();
        // With groups, the space for a search would be 750 MB for the browsers.
        let config = Regex::config()
            .match_kind(MatchKind::All)
            .which_captures(WhichCaptures::None);
        Self {
            any: compile(&sources, config),
            patterns,
        }
    }

    /// What the first entry that matches `text` says.
    fn first(&self, text: &str) -> Option<Named> {
        let mut matching = PatternSet::new(self.patterns.len());
        self.any
            .which_overlapping_matches(&Input::new(text), &mut matching);
        matching
            .iter()
            .find_map(|id| self.patterns[id.as_usize()].read(text))
    }
}

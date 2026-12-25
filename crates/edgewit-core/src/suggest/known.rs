//! The names that OpenSearch 3.10.1 knows, from which it chooses what a wrong name may have meant. Dumped from its own
//! registries, with the names that Edgewit refuses. In a list of fields, a line has a name and then the fields.

type Names = Vec<&'static str>;

/// The queries.
#[must_use]
pub fn queries() -> Names {
    include_str!("known/query_names.txt").lines().collect()
}

/// The aggregations.
#[must_use]
pub fn aggregations() -> Names {
    include_str!("known/aggregation_names.txt")
        .lines()
        .collect()
}

/// The settings of an index.
#[must_use]
pub fn settings() -> Names {
    include_str!("known/settings.txt").lines().collect()
}

/// The fields of the object that OpenSearch's parser `parser` reads; none for a parser that suggests nothing.
#[must_use]
pub fn object(parser: &str) -> Names {
    of(include_str!("known/objects.txt"), parser)
}

/// The fields of the aggregation `name`.
#[must_use]
pub fn aggregation(name: &str) -> Names {
    of(include_str!("known/aggregations.txt"), name)
}

/// The fields of the source `name` of a `composite`.
#[must_use]
pub fn source(name: &str) -> Names {
    of(include_str!("known/sources.txt"), name)
}

/// The fields of the rule `name` of `intervals`.
#[must_use]
pub fn rule(name: &str) -> Names {
    of(include_str!("known/rules.txt"), name)
}

fn of(lines: &'static str, name: &str) -> Names {
    let fields = |line: &'static str| {
        let mut words = line.split(' ');
        (words.next() == Some(name)).then(|| words.collect())
    };
    lines.lines().find_map(fields).unwrap_or_default()
}

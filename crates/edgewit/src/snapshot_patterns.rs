//! The `indices` of a restore or a clone, which are names and patterns of what a snapshot holds (ADR 0360). As in
//! OpenSearch, and unlike in an index expression, `-` excludes wherever it stands, a list of nothing but exclusions
//! starts from every index, and `+` adds.

/// What a list of names and patterns chooses.
#[derive(Debug, PartialEq, Eq)]
pub struct Patterns<'a> {
    pub chosen: Vec<&'a str>,
    /// Taken out of what is chosen.
    pub excluded: Vec<&'a str>,
}

impl<'a> Patterns<'a> {
    #[must_use]
    pub fn of(list: &'a [String]) -> Self {
        let (excluded, chosen): (Vec<&str>, Vec<&str>) = list
            .iter()
            .map(String::as_str)
            .partition(|pattern| pattern.starts_with('-'));
        let mut chosen: Vec<&str> = chosen
            .into_iter()
            .map(|pattern| match pattern {
                "_all" => "*",
                _ => pattern.strip_prefix('+').unwrap_or(pattern),
            })
            .collect();
        if chosen.is_empty() && !excluded.is_empty() {
            chosen.push("*");
        }
        Self {
            chosen,
            excluded: excluded.iter().map(|pattern| &pattern[1..]).collect(),
        }
    }
}

#[cfg(test)]
mod tests;

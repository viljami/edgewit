use crate::ppl::parser::parse;

/// Queries that do not parse, and the part that is no valid term.
const REFUSED: &[(&str, &str)] = &[
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap",
        "[<EOF>]",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1x",
        "[1]",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap day",
        "[day]",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d align=start",
        "[start]",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap 1d series=bad",
        "[bad]",
    ),
    (
        "source=tw | where @timestamp > '2024-07-01 00:00:00' and @timestamp < '2024-07-05 00:00:00' | timechart span=6h sum(n) as s | timewrap series=short 1d",
        "[series]",
    ),
];

#[test]
fn what_does_not_parse_is_named() {
    let wrong: Vec<_> = REFUSED
        .iter()
        .map(|(query, part)| (*query, *part, parse(query).map_err(|error| error.details)))
        .filter(|(_, part, found)| {
            let start = format!("{part} is not a valid term at this part of the query: ");
            !found.as_ref().is_err_and(|error| error.starts_with(&start))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

use crate::ppl::parser::parse;

/// Queries that do not parse, and the part that is no valid term.
const REFUSED: &[(&str, &str)] = &[
    ("graphlookup emp start=null edge=boss-->name as r", "[null]"),
    (
        "source=trav | graphLookup emp start=air edge=boss-->name",
        "[<EOF>]",
    ),
    (
        "source=trav | graphLookup emp edge=boss-->name as r",
        "[edge]",
    ),
    (
        "source=trav | graphLookup emp start=air edge=boss-name as r",
        "[as]",
    ),
    (
        "source=trav | sort id | graphLookup emp start=air edge=boss-->name filter=pay>20 as r",
        "[pay]",
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name as r as s",
        "[as]",
    ),
    (
        "source=trav | sort id | graphlookup emp start=air edge=boss-->name maxDepth=x as r",
        "[x]",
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

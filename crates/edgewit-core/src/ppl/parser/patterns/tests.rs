use crate::ppl::parser::parse;

/// Queries that do not parse, and the part that is no valid term.
const REFUSED: &[(&str, &str)] = &[
    (
        "source=lg | patterns m mode=aggregation new_field='h' by h",
        "[by]",
    ),
    (
        "source=lg | sort id | patterns m method=brain mode=label by h | fields id, h, patterns_field",
        "[by]",
    ),
    (
        "source=lg | patterns m method=brain mode=aggregation by h",
        "[by]",
    ),
    ("source=lg | patterns m method=bad", "[bad]"),
    ("source=lg | patterns m mode=bad", "[bad]"),
    ("source=lg | patterns m new_field=p | head 1", "[p]"),
    ("source=lg | patterns", "[<EOF>]"),
    (
        "source=lg | patterns m method=brain mode=aggregation show_numbered_token=true by h",
        "[by]",
    ),
    ("source=lg | patterns m by h, mode=aggregation", "[=]"),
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

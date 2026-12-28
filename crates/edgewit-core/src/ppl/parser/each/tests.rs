use crate::ppl::parser::parse;

/// Queries that do not parse, and the part that is no valid term.
const REFUSED: &[(&str, &str)] = &[
    (
        "source=fx | sort id | fields id, n | foreach id, n [eval <<FIELD>> = <<FIELD>> * 10]",
        "[,]",
    ),
    ("source=fx | sort id | fields id | foreach id", "[<EOF>]"),
    (
        "source=fx | sort id | fields id | foreach id [fields id]",
        "[fields]",
    ),
    (
        "source=fx | sort id | fields id | foreach id [eval <<FIELD>> = 1 | eval b = 2]",
        "[|]",
    ),
    (
        "source=fx | sort id | fields id | foreach id bad=1 [eval x = 1]",
        "[=]",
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

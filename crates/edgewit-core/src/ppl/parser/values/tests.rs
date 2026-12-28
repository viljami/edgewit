use crate::ppl::parser::parse;

/// Queries that do not parse, and the part that is no valid term.
const REFUSED: &[(&str, &str)] = &[
    (
        "source=fx | sort id | convert num(id, n) | fields id",
        "[,]",
    ),
    (
        "source=fx | sort id | convert num(id + 1) | fields id",
        "[+]",
    ),
    ("source=fx | sort id | convert num(*) | fields id", "[*]"),
    ("source=fx | sort id | convert num(id) x | fields id", "[|]"),
    ("source=fx | sort id | convert | fields id", "[|]"),
    (
        "source=fx | sort id | fields id, j | spath input=j path={0} output=x",
        "[{]",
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

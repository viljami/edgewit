use crate::ppl::parser::parse;

/// Commands that are refused before anything is read, and why (ADR 0414).
const REFUSED: &[(&str, &str)] = &[
    (
        "bin n bins=1 | fields id, n",
        "The bins parameter must be between 2 and 50000, got: 1",
    ),
    (
        "bin n bins=50001 | fields id, n",
        "The bins parameter must be between 2 and 50000, got: 50001",
    ),
    (
        "bin @timestamp start='2024-01-01' end='2024-02-01' | fields id, `@timestamp`",
        "['2024-01-01'] is not a valid term at this part of the query: 'source=events | bin @timestamp start='2024-01-01'' <-- HERE.",
    ),
    (
        "bin n span=-1 | fields id, n",
        "[-1] is not a valid term at this part of the query: 'source=events | bin n span=-1' <-- HERE.",
    ),
    (
        "bin n span=10 span=5 | fields id, n",
        "Duplicate span parameter in bin command",
    ),
    (
        "bin n bins=0",
        "The bins parameter must be between 2 and 50000, got: 0",
    ),
    (
        "bin @timestamp span=1.5h | fields id, `@timestamp`",
        "Span length [1.5h] is invalid: floating-point time intervals are not supported.",
    ),
    (
        "bin n span=abc",
        "[abc] is not a valid term at this part of the query: 'source=events | bin n span=abc' <-- HERE.",
    ),
    (
        "bin n span='10' | fields id, n",
        "['10'] is not a valid term at this part of the query: 'source=events | bin n span='10'' <-- HERE.",
    ),
    (
        "bin n span=2.5h | fields id, n",
        "Span length [2.5h] is invalid: floating-point time intervals are not supported.",
    ),
    (
        "bin n minspan=log10 | fields id, n",
        "[log10] is not a valid term at this part of the query: 'source=events | bin n minspan=log10' <-- HERE.",
    ),
    (
        "bin n bins=3 bins=4 | fields id, n",
        "Duplicate bins parameter in bin command",
    ),
    (
        "bin n as z span=3 | fields z",
        "[span] is not a valid term at this part of the query: 'source=events | bin n as z span' <-- HERE.",
    ),
    (
        "mvexpand l limit=-1",
        "[-1] is not a valid term at this part of the query: 'source=events | mvexpand l limit=-1' <-- HERE.",
    ),
    (
        "mvexpand l limit=x",
        "[x] is not a valid term at this part of the query: 'source=events | mvexpand l limit=x' <-- HERE.",
    ),
    (
        "expand id, k",
        "[,] is not a valid term at this part of the query: 'source=events | expand id,' <-- HERE.",
    ),
    (
        "mvcombine id delim=3",
        "[3] is not a valid term at this part of the query: 'source=events | mvcombine id delim=3' <-- HERE.",
    ),
    (
        "fields id, l | mvexpand l limit=0",
        "Limit must be a positive number, got: 0",
    ),
    (
        "bin n aligntime=soon",
        "[soon] is not a valid term at this part of the query: 'source=events | bin n aligntime=soon' <-- HERE.",
    ),
    (
        "bin n span=xlog10",
        "[xlog10] is not a valid term at this part of the query: 'source=events | bin n span=xlog10' <-- HERE.",
    ),
    (
        "bin n span=logx",
        "[logx] is not a valid term at this part of the query: 'source=events | bin n span=logx' <-- HERE.",
    ),
    (
        "bin n span=log",
        "[log] is not a valid term at this part of the query: 'source=events | bin n span=log' <-- HERE.",
    ),
];

#[test]
fn bad_commands_are_refused() {
    let found = REFUSED.iter().map(|(command, _)| {
        let query = parse(&format!("source=events | {command}"));
        query.err().map(|error| error.details)
    });
    let expected = REFUSED.iter().map(|(_, why)| Some((*why).to_owned()));

    assert_eq!(found.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
}

use crate::ppl::parser::parse;

/// Commands that are refused before anything is read, and why (ADR 0414).
const REFUSED: &[(&str, &str)] = &[
    (
        "sort id | streamstats window=-1 sum(n) as s | fields id, s",
        "Window size must be >= 0, but got: -1",
    ),
    (
        "sort id | streamstats avg(p) as p by h window=2",
        "[window] is not a valid term at this part of the query: 'source=events | sort id | streamstats avg(p) as p by h window' <-- HERE.",
    ),
    (
        "sort id | streamstats count(), | fields id",
        "[|] is not a valid term at this part of the query: 'source=events | sort id | streamstats count(), |' <-- HERE.",
    ),
    (
        "sort id | streamstats count() sum(n) | fields id",
        "[sum] is not a valid term at this part of the query: 'source=events | sort id | streamstats count() sum' <-- HERE.",
    ),
    (
        "sort id | streamstats by k",
        "[by] is not a valid term at this part of the query: 'source=events | sort id | streamstats by' <-- HERE.",
    ),
    (
        "sort id | streamstats window=x count()",
        "[x] is not a valid term at this part of the query: 'source=events | sort id | streamstats window=x' <-- HERE.",
    ),
    (
        "chart count() over span(n, 50) by k",
        "[(] is not a valid term at this part of the query: 'source=events | chart count() over span(' <-- HERE.",
    ),
    (
        "chart count() by span(n, 50), k",
        "[(] is not a valid term at this part of the query: 'source=events | chart count() by span(' <-- HERE.",
    ),
    (
        "chart count() over k by span(n, 50)",
        "[(] is not a valid term at this part of the query: 'source=events | chart count() over k by span(' <-- HERE.",
    ),
    (
        "chart count() over span(`@timestamp`, 1h) by h",
        "[(] is not a valid term at this part of the query: 'source=events | chart count() over span(' <-- HERE.",
    ),
    (
        "chart count() by h, k, b",
        "[,] is not a valid term at this part of the query: 'source=events | chart count() by h, k,' <-- HERE.",
    ),
    (
        "chart count() over h, k",
        "[,] is not a valid term at this part of the query: 'source=events | chart count() over h,' <-- HERE.",
    ),
    (
        "chart sum(n), count() by h",
        "[,] is not a valid term at this part of the query: 'source=events | chart sum(n),' <-- HERE.",
    ),
    (
        "chart limit=1 limit=2 count() over h by k",
        "Duplicate limit parameter",
    ),
    (
        "timechart span=1h usenull=false count() by k",
        "[usenull] is not a valid term at this part of the query: 'source=events | timechart span=1h usenull' <-- HERE.",
    ),
    (
        "timechart span=1h nullstr='x' count() by k",
        "[nullstr] is not a valid term at this part of the query: 'source=events | timechart span=1h nullstr' <-- HERE.",
    ),
    (
        "timechart count(), sum(n)",
        "[,] is not a valid term at this part of the query: 'source=events | timechart count(),' <-- HERE.",
    ),
    (
        "timechart",
        "[<EOF>] is not a valid term at this part of the query: 'source=events | timechart' <-- HERE.",
    ),
    (
        "timechart span=1h count() by k, h",
        "[,] is not a valid term at this part of the query: 'source=events | timechart span=1h count() by k,' <-- HERE.",
    ),
    (
        "stats per_second(n)",
        "per_second function can only be used within timechart command",
    ),
    (
        "chart per_second(n) by h",
        "per_second function can only be used within timechart command",
    ),
    (
        "stats row_number()",
        "[row_number] is not a valid term at this part of the query: 'source=events | stats row_number' <-- HERE.",
    ),
    (
        "timechart span=10 per_second(n)",
        "A rate needs a span with a unit",
    ),
    (
        "stats sum()",
        "[)] is not a valid term at this part of the query: 'source=events | stats sum()' <-- HERE.",
    ),
    (
        "stats row_number()",
        "[row_number] is not a valid term at this part of the query: 'source=events | stats row_number' <-- HERE.",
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

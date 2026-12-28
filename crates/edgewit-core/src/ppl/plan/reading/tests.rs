use rstest::rstest;

use super::{Reading, needed};
use crate::ppl::{parser::parse, plan::plan};

fn reading(query: &str, most: Option<u64>) -> Reading {
    parse(query)
        .and_then(|query| plan(&query))
        .unwrap_or_else(|error| panic!("{error:?}"))
        .reading(most)
}

#[rstest]
#[case::every_row("fields k", Some(7), Some(7))]
#[case::all("fields k", None, None)]
#[case::head("head 3 from 2 | eval a = 1", Some(7), Some(5))]
#[case::head_of_fewer("head 9 from 2", Some(7), Some(9))]
#[case::head_of_all("head 9", None, Some(9))]
#[case::a_filter("where n > 1 | head 3", Some(7), None)]
#[case::a_pattern("regex k = 'a' | head 3", Some(7), None)]
#[case::a_filter_after("head 3 | where n > 1", Some(7), Some(3))]
#[case::groups("stats count() | head 3", Some(7), None)]
#[case::an_order("sort n | head 3", Some(7), None)]
#[case::totals("addtotals | head 3", Some(7), Some(3))]
#[case::totals_of_columns("addtotals col=true", Some(7), None)]
#[case::ranges_of_a_width("bin n span=5 | head 3", Some(7), Some(3))]
#[case::ranges_of_all("bin n | head 3", Some(7), None)]
#[case::lists_apart("expand k | head 3", Some(7), None)]
#[case::rows_so_far("streamstats count() | head 3", Some(7), Some(3))]
#[case::rows_after("append [source=b] | head 3", Some(7), Some(3))]
#[case::columns("appendcol [fields n]", Some(7), Some(7))]
#[case::a_union("union b", Some(7), Some(7))]
#[case::a_lookup("lookup b k", Some(7), Some(7))]
#[case::a_graph("graphlookup b start=k edge=x-->k as r", Some(7), Some(7))]
#[case::a_graph_of_all("graphlookup b start=k edge=x-->k batchMode=true as r", Some(7), None)]
#[case::marks("patterns k | head 3", Some(7), Some(3))]
#[case::counted_marks("patterns k mode=aggregation | head 3", Some(7), None)]
#[case::compared_lines("patterns k method=brain | head 3", Some(7), None)]
#[case::a_left_join("left join k b", Some(7), Some(7))]
#[case::a_join("join k b", Some(7), None)]
#[case::a_pipeline("appendpipe [stats count()]", Some(7), None)]
fn a_query_needs_the_first_rows(
    #[case] commands: &str,
    #[case] most: Option<u64>,
    #[case] expected: Option<u64>,
) {
    let query =
        parse(&format!("source=a | {commands}")).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(needed(&query.commands, most), expected);
}

/// The limit of the search, whether pages are read, the commands on each and after them, and the rows needed.
#[rstest]
#[case::one_search("", Some(10_000), (Some(10_000), false, 0, 0, Some(10_000)))]
#[case::a_statement_around("", None, (None, true, 0, 0, None))]
#[case::by_row("| rex field=k '(?<a>.)' | fields a", Some(10_000), (Some(10_000), false, 2, 0, Some(10_000)))]
#[case::few_by_row("| flatten o | head 5", Some(10_000), (Some(5), false, 1, 1, Some(5)))]
#[case::filtered("| regex k = 'a' | head 5", Some(10_000), (None, true, 1, 1, Some(5)))]
#[case::filtered_to_the_end("| regex k = 'a'", Some(10_000), (None, true, 1, 0, Some(10_000)))]
#[case::grouped("| flatten o | dedup k", Some(10_000), (None, true, 1, 1, None))]
#[case::a_head("| head 5 | dedup k", Some(10_000), (Some(5), false, 0, 1, None))]
#[case::a_long_head("| head 9999 from 2 | dedup k", Some(10_000), (None, true, 0, 2, Some(10_001)))]
#[case::the_longest_head("| head 9999 from 1 | dedup k", Some(10_000), (Some(9_999), false, 0, 1, None))]
#[case::sorted("| sort n | regex k = 'a' | head 5", Some(10_000), (None, true, 0, 2, None))]
#[case::sorted_few("| sort n | flatten o | head 5", Some(10_000), (Some(5), false, 1, 1, Some(5)))]
fn no_more_rows_are_read_than_needed(
    #[case] commands: &str,
    #[case] most: Option<u64>,
    #[case] expected: (Option<u64>, bool, usize, usize, Option<u64>),
) {
    let found = reading(&format!("source=a {commands}"), most);

    assert_eq!(
        (
            found.select.limit,
            found.is_paged,
            found.each.len(),
            found.rest.len(),
            found.most
        ),
        expected
    );
}

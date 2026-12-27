use rstest::rstest;

use super::*;

fn row(node: &str, group: &str) -> Row {
    Row {
        node: node.to_owned(),
        group: group.to_owned(),
        counts: Counts::default(),
    }
}

/// Two groups on each of two nodes.
fn rows() -> Vec<Row> {
    vec![
        row("n2", "a"),
        row("n1", "b"),
        row("n2", "b"),
        row("n1", "a"),
    ]
}

/// All pages of `rows`, each as the names of its rows.
fn pages(paging: Paging) -> Vec<String> {
    let (mut pages, mut token) = (Vec::new(), None);
    loop {
        let (rows, next) = page(rows(), paging, token.as_deref()).expect("a page");
        let names = rows.iter().map(|row| format!("{}{}", row.node, row.group));
        pages.push(names.collect::<Vec<_>>().join(" "));
        token = next;
        if token.is_none() {
            return pages;
        }
    }
}

#[rstest]
#[case::by_node(3, false, false, &["n1a n1b n2a", "n2b"])]
#[case::by_group(3, true, false, &["n1a n2a n1b", "n2b"])]
#[case::downwards(2, false, true, &["n2b n2a", "n1b n1a"])]
#[case::groups_downwards(1, true, true, &["n2b", "n1b", "n2a", "n1a"])]
#[case::one_page(4, false, false, &["n1a n1b n2a n2b"])]
fn rows_come_in_pages(
    #[case] size: usize,
    #[case] by_group: bool,
    #[case] descending: bool,
    #[case] expected: &[&str],
) {
    let paging = Paging {
        size,
        by_group,
        descending,
    };
    assert_eq!(pages(paging), expected);
}

const FIRST: Paging = Paging {
    size: 1,
    by_group: false,
    descending: false,
};

/// The token that OpenSearch 3.10.1 gave for a page of these groups.
#[test]
fn a_token_is_opensearchs() {
    let node = "Vaez1kJMRju2ewRK3NxvKA";
    let groups = [
        "DEFAULT_WORKLOAD_GROUP",
        "KpTwemjzQjCndlZ4hboMLg",
        "egJAIoioTgyIn68Rs4TG2w",
        "qrgYVjL3Rw-u2AEANO0czg",
    ];
    let rows = groups.map(|group| row(node, group)).to_vec();
    let (_, token) = page(rows, FIRST, None).expect("a page");
    let expected = "VmFlejFrSk1SanUyZXdSSzNOeHZLQXxERUZBVUxUX1dPUktMT0FEX0dST1VQfDR8ZjBhNDk2ODFiNzU0MjYxMDEyNTk3ODEyZm\
                    ZlY2Y4YjM3OWMzZmJjMDJmNWJiNzlkYjM2ZDFjNjkxOGZlMzg3NHxBU0N8Tk9ERV9JRA==";
    assert_eq!(token.as_deref(), Some(expected));
}

/// OpenSearch 3.10.1's words.
#[rstest]
#[case::no_token("x", TAINTED)]
#[case::no_text("/w==", TAINTED)]
#[case::one_part("eA==", "Invalid pagination token format")]
#[case::empty_part(&STANDARD.encode("n1| |1|h|ASC|NODE_ID"), "Invalid pagination token format")]
fn another_token_is_refused(#[case] token: &str, #[case] details: &str) {
    assert_eq!(page(rows(), FIRST, Some(token)), Err(details.to_owned()));
}

#[test]
fn a_token_of_a_group_that_is_gone_is_refused() {
    let token = STANDARD.encode("n1|c|4|h|ASC|NODE_ID");
    let refused = page(rows(), FIRST, Some(&token));
    assert_eq!(refused, Err(format!("Invalid or outdated token: {token}")));
}

#[test]
fn a_row_has_a_cell_in_each_column() {
    let mut row = row("n", "g");
    row.counts.total_completions = 1;
    row.counts.total_rejections = 2;
    row.counts.total_cancellations = 3;
    row.counts.total_throttled = 4;
    row.counts.total_would_throttle = 5;
    row.counts.cpu.current_usage = 0.5;
    row.counts.memory.current_usage = 0.25;
    let shown = |column: &str| cell(Some(&row), false, column);
    let numbers = [
        "TOTAL_COMPLETIONS",
        "TOTAL_REJECTIONS",
        "TOTAL_CANCELLATIONS",
        "TOTAL_THROTTLED",
        "TOTAL_WOULD_THROTTLE",
    ];
    let expected = [1, 2, 3, 4, 5].map(Cell::Number);
    assert_eq!(numbers.map(shown), expected);
    let texts = [
        "NODE_ID",
        "WORKLOAD_GROUP_ID",
        "CPU_USAGE",
        "MEMORY_USAGE",
        "|",
    ];
    let expected = ["n", "g", "0.5", "0.25", "|"].map(Cell::from);
    assert_eq!(texts.map(shown), expected);
}

#[rstest]
#[case(true, "-")]
#[case(false, "|")]
fn the_last_line_ends_the_pages(#[case] is_empty: bool, #[case] line: &str) {
    let shown = |column: &str| cell(None, is_empty, column);
    let expected = ["No more pages available", "-", line].map(Cell::from);
    assert_eq!(["NODE_ID", "CPU_USAGE", "|"].map(shown), expected);
}

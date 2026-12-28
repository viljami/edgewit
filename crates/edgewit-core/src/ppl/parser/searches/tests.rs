use rstest::rstest;

use crate::{
    ppl::{
        command::{Command, Join, Kept, On},
        parser::{Query, parse},
    },
    sql::SqlError,
};

fn parsed(query: &str) -> Query {
    parse(query).unwrap_or_else(|error| panic!("{error:?}"))
}

fn first(commands: &str) -> Command {
    parsed(&format!("source=a | {commands}"))
        .commands
        .swap_remove(0)
}

fn join(command: &str) -> Join {
    match first(command) {
        Command::Join(join) => *join,
        other => panic!("{other:?}"),
    }
}

fn error(query: &str) -> SqlError {
    parse(query)
        .err()
        .unwrap_or_else(|| panic!("{query} parses"))
}

#[rstest]
#[case::plain("join on x = 1 b", Kept::Pairs)]
#[case::inner("inner join on x = 1 b", Kept::Pairs)]
#[case::left("LEFT join on x = 1 b", Kept::Left)]
#[case::left_outer("left outer join on x = 1 b", Kept::Left)]
#[case::outer("outer join on x = 1 b", Kept::Left)]
#[case::semi("semi join on x = 1 b", Kept::Matched)]
#[case::left_semi("left semi join on x = 1 b", Kept::Matched)]
#[case::anti("anti join on x = 1 b", Kept::Unmatched)]
#[case::left_anti("left anti join on x = 1 b", Kept::Unmatched)]
#[case::of_type("join type=anti on x = 1 b", Kept::Unmatched)]
fn a_join_keeps_rows(#[case] command: &str, #[case] expected: Kept) {
    assert_eq!(join(command).kept, expected);
}

#[test]
fn a_join_has_options() {
    let found = join("join max=2, overwrite=false left=l right=r on l.k = r.k b");

    assert_eq!(
        (found.left, found.right, found.most, found.search),
        (
            Some("l".to_owned()),
            Some("r".to_owned()),
            Some(2),
            Query::of_index("b".to_owned())
        )
    );
    assert!(matches!(found.on, On::Condition(_)));
}

#[rstest]
#[case::alias("join k b as r", Some("r"))]
#[case::none("join k b", None)]
#[case::of_a_search("join k [source=b] as r", Some("r"))]
fn the_search_of_a_join_has_a_name(#[case] command: &str, #[case] expected: Option<&str>) {
    let found = join(command);

    assert_eq!(
        (found.right.as_deref(), found.search.index.as_str()),
        (expected, "b")
    );
}

#[rstest]
#[case::every("join b", &[], true)]
#[case::every_of_a_search("join [source=b]", &[], true)]
#[case::one("join k b", &["k"], true)]
#[case::commas("join k, n b", &["k", "n"], true)]
#[case::spaces("join k n [source=b]", &["k", "n"], true)]
#[case::the_first_kept("join overwrite=false k b", &["k"], false)]
#[case::a_field_named_left("join left b", &["left"], true)]
fn a_join_is_by_fields(#[case] command: &str, #[case] names: &[&str], #[case] overwrites: bool) {
    assert_eq!(
        join(command).on,
        On::Fields {
            names: names.iter().map(|&name| name.to_owned()).collect(),
            overwrites
        }
    );
}

#[rstest]
#[case::one("join on k b", &["k"])]
#[case::two("join where k and n b", &["k", "n"])]
fn a_condition_of_names_is_that_they_are_equal(#[case] command: &str, #[case] names: &[&str]) {
    let names = names.iter().map(|&name| name.to_owned()).collect();

    assert_eq!(join(command).on, On::Same(names));
}

#[test]
fn no_most_is_all() {
    assert_eq!(join("join max=0 k b").most, None);
}

#[rstest]
#[case::nothing("append []")]
#[case::commands_without_a_source("append [ | fields k | head 1 ]")]
fn an_append_may_have_no_rows(#[case] command: &str) {
    assert_eq!(first(command), Command::Append(None));
}

#[test]
fn commands_beside_the_rows_run_on_their_index() {
    let query = parsed(
        "source=a, b k = 'x' | append [source=c | appendcol [head 1]] | appendcol override=true [head 1]",
    );

    let indices: Vec<&str> = query
        .commands
        .iter()
        .flat_map(Command::searches)
        .map(|search| search.index.as_str())
        .collect();
    assert_eq!(indices, ["c", "a,b"]);
    assert!(matches!(
        &query.commands[1],
        Command::AppendColumns { replaces: true, search } if search.filter.is_none()
    ));
}

#[rstest]
#[case::one("source=a", &["a"])]
#[case::each_command(
    "source=a | append [source=b | join k c] | union d, [source=e] | lookup f k | appendpipe [append [source=g]]",
    &["a", "b", "c", "d", "e", "f", "g"]
)]
#[case::a_start("| multisearch [source=a] [source=b]", &["a", "b"])]
#[case::a_union("union a b", &["a", "b"])]
#[case::a_union_inside("source=a | append [| union b, c]", &["a", "b", "c"])]
fn a_query_reads_every_index_that_it_names(#[case] query: &str, #[case] expected: &[&str]) {
    let query = parsed(query);
    let mut found = query.indices();
    found.sort_unstable();

    assert_eq!(found, expected);
}

#[rstest]
#[case::one_search(
    "| multisearch [source=a]",
    "SyntaxCheckException",
    "Multisearch command requires at least two subsearches. Provided: 1"
)]
#[case::no_search(
    "| multisearch",
    "SyntaxCheckException",
    "Multisearch command requires at least two subsearches. Provided: 0"
)]
#[case::one_dataset(
    "| union a",
    "IllegalArgumentException",
    "Union command requires at least two datasets. Provided: 1"
)]
#[case::right(
    "source=a | right join k b",
    "SemanticCheckException",
    "Join type RIGHT is performance sensitive. Set plugins.calcite.all_join_types.allowed to true to enable it."
)]
#[case::full(
    "source=a | full outer join k b",
    "SemanticCheckException",
    "Join type FULL is performance sensitive. Set plugins.calcite.all_join_types.allowed to true to enable it."
)]
#[case::cross(
    "source=a | join type=cross k b",
    "SemanticCheckException",
    "Join type CROSS is performance sensitive. Set plugins.calcite.all_join_types.allowed to true to enable it."
)]
#[case::unknown(
    "source=a | semi left join k b",
    "SyntaxCheckException",
    "[left] is not a valid term at this part of the query: 'source=a | semi left' <-- HERE."
)]
#[case::unknown_type(
    "source=a | join type=foo k b",
    "SyntaxCheckException",
    "[foo] is not a valid term at this part of the query: 'source=a | join type=foo' <-- HERE."
)]
#[case::two_types(
    "source=a | left join type=left k b",
    "SemanticCheckException",
    "Join type is ambiguous, remove either the join type before JOIN keyword or 'type=' option."
)]
#[case::fewer_than_none(
    "source=a | join max=-1 k b",
    "SemanticCheckException",
    "max option must be a positive integer"
)]
#[case::columns_of_nothing(
    "source=a | appendcol []",
    "SyntaxCheckException",
    "[]] is not a valid term at this part of the query: 'source=a | appendcol []' <-- HERE."
)]
#[case::no_pipe_there(
    "source=a | appendcol [| head 1]",
    "SyntaxCheckException",
    "[|] is not a valid term at this part of the query: 'source=a | appendcol [|' <-- HERE."
)]
#[case::a_pipeline_of_nothing(
    "source=a | appendpipe []",
    "SyntaxCheckException",
    "[]] is not a valid term at this part of the query: 'source=a | appendpipe []' <-- HERE."
)]
#[case::an_open_bracket(
    "source=a | append [source=b",
    "SyntaxCheckException",
    "[<EOF>] is not a valid term at this part of the query: 'source=a | append [source=b' <-- HERE."
)]
#[case::a_bracket_alone(
    "source=a ]",
    "SyntaxCheckException",
    "[]] is not a valid term at this part of the query: 'source=a ]' <-- HERE."
)]
#[case::searches_in_the_middle(
    "source=a | multisearch [source=b] [source=c]",
    "SyntaxCheckException",
    "[multisearch] is not a valid term at this part of the query: 'source=a | multisearch' <-- HERE."
)]
#[case::another_word(
    "source=a | left fields k",
    "SyntaxCheckException",
    "[fields] is not a valid term at this part of the query: 'source=a | left fields' <-- HERE."
)]
#[case::a_pipe_first(
    "| source=a",
    "SyntaxCheckException",
    "[source] is not a valid term at this part of the query: '| source' <-- HERE."
)]
fn a_query_that_cannot_be_is_refused(
    #[case] query: &str,
    #[case] kind: &str,
    #[case] details: &str,
) {
    let found = error(query);

    assert_eq!(
        (found.kind.as_str(), found.details.as_str()),
        (kind, details)
    );
}

#[rstest]
#[case::as_deep_as_may_be(20, true)]
#[case::too_deep(21, false)]
fn searches_are_only_so_deep_in_each_other(#[case] depth: usize, #[case] is_read: bool) {
    let query = format!(
        "source=a | {}head 1{}",
        "appendpipe [".repeat(depth),
        "]".repeat(depth)
    );

    let found = parse(&query).map(|_| ()).map_err(|error| error.details);

    let refused = "A query may have searches in brackets up to 20 levels deep".to_owned();
    assert_eq!(found, if is_read { Ok(()) } else { Err(refused) });
}

#[test]
fn searches_beside_each_other_are_not_deeper() {
    let query = format!("source=a {}", "| appendpipe [head 1] ".repeat(30));
    assert_eq!(parse(&query).map(|query| query.commands.len()), Ok(30));
}

#[test]
fn a_name_with_its_index_before_it_is_a_condition() {
    let on = join("join on l.k b").on;
    assert!(matches!(on, On::Condition(_)), "{on:?}");
}

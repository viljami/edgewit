use rstest::rstest;

use crate::{
    ppl::{command::Command, parser::parse, syntax},
    sql::{SqlError, expression::Expr},
};

fn commands(text: &str) -> Result<Vec<Command>, SqlError> {
    parse(&format!("source=a | {text}")).map(|query| query.commands)
}

#[rstest]
#[case::commas("fields a, b", false, &["a", "b"])]
#[case::spaces("fields a b", false, &["a", "b"])]
#[case::both("fields + a b, c", false, &["a", "b", "c"])]
#[case::patterns("fields a* *b*, *", false, &["a*", "*b*", "*"])]
#[case::a_quoted_pattern("fields `a*` b", false, &["a*", "b"])]
#[case::a_quoted_name_after_a_pattern("fields *`b`", false, &["*", "b"])]
#[case::left_out("table - a, o.b*", true, &["a", "o.b*"])]
fn fields_reads_names_and_patterns(
    #[case] text: &str,
    #[case] exclude: bool,
    #[case] names: &[&str],
) {
    let names = names.iter().map(|name| (*name).to_owned()).collect();

    assert_eq!(commands(text), Ok(vec![Command::Fields { exclude, names }]));
}

#[test]
fn rename_reads_pairs_with_or_without_commas() {
    let pairs = [("a", "b"), ("c*", "*d"), ("e", "f")];
    let pairs = pairs.map(|(from, to)| (from.to_owned(), to.to_owned()));

    assert_eq!(
        commands("rename a as b, c* as *d e as f"),
        Ok(vec![Command::Rename(pairs.to_vec())])
    );
}

/// How `sort` orders by each field: its name, what is compared, and whether ascending.
fn sorted(text: &str) -> Vec<(String, Option<String>, bool)> {
    let Ok(commands) = commands(text) else {
        panic!("{:?}", commands(text));
    };
    let Some(Command::Sort(order)) = commands.first() else {
        panic!("{commands:?}");
    };
    order
        .iter()
        .map(|by| {
            assert_eq!(by.nulls_first, by.ascending);
            let kind = match &by.expr {
                Expr::Cast(_, kind) => Some(kind.clone()),
                _ => None,
            };
            (by.field.clone(), kind, by.ascending)
        })
        .collect()
}

#[rstest]
#[case::plain("sort a", None, true)]
#[case::plus("sort + a", None, true)]
#[case::minus("sort - a", None, false)]
#[case::asc("sort a asc", None, true)]
#[case::a("sort a a", None, true)]
#[case::desc("sort a desc", None, false)]
#[case::d("sort a d", None, false)]
#[case::auto("sort auto(a)", None, true)]
#[case::numbers("sort - num(a)", Some("double"), false)]
#[case::texts("sort str(a) desc", Some("string"), false)]
#[case::addresses("sort IP(a)", Some("ip"), true)]
fn sort_reads_the_direction(
    #[case] text: &str,
    #[case] kind: Option<&str>,
    #[case] ascending: bool,
) {
    assert_eq!(
        sorted(text),
        [("a".to_owned(), kind.map(str::to_owned), ascending)]
    );
}

#[rstest]
#[case::some("sort 3 a", Some(3))]
#[case::all("sort 0 a", None)]
#[case::less_than_none("sort -1 a", None)]
fn sort_keeps_the_first_rows(#[case] text: &str, #[case] kept: Option<u64>) {
    let found = commands(text).unwrap_or_else(|error| panic!("{error:?}"));
    let heads: Vec<_> = found
        .iter()
        .filter_map(|command| match command {
            Command::Head { count, from: 0 } => Some(*count),
            _ => None,
        })
        .collect();

    assert_eq!(heads, Vec::from_iter(kept));
    assert!(matches!(found[0], Command::Sort(_)));
}

#[rstest]
#[case::before_and_after(
    "sort - a, b desc",
    SqlError {
        status: 400,
        kind: "SemanticCheckException".to_owned(),
        reason: "Invalid Query".to_owned(),
        details: "Cannot mix prefix (+/-) and suffix (asc/desc) sort direction syntax in the same command."
            .to_owned(),
    }
)]
#[case::a_sign_and_a_word("sort - a desc", syntax("desc", "source=a | sort - a desc"))]
#[case::an_unknown_function("sort abs(a)", syntax("(", "source=a | sort abs("))]
#[case::no_name("fields", syntax("<EOF>", "source=a | fields"))]
#[case::a_comma_at_the_end("fields a,", syntax("<EOF>", "source=a | fields a,"))]
#[case::no_new_name("rename a b", syntax("b", "source=a | rename a b"))]
fn bad_names_are_refused(#[case] text: &str, #[case] error: SqlError) {
    assert_eq!(commands(text), Err(error));
}

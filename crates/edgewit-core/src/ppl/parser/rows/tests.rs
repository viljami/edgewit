use rstest::rstest;

use crate::{
    ppl::{
        command::{Command, Fill, Rex, Totals, Trend},
        parser::parse,
        syntax,
    },
    sql::{SqlError, expression::Expr},
};

fn command(text: &str) -> Result<Command, SqlError> {
    parse(&format!("source=a | {text}")).map(|query| {
        let [command] = &query.commands[..] else {
            panic!("{:?}", query.commands);
        };
        command.clone()
    })
}

fn rex(pattern: &str) -> Rex {
    Rex {
        field: "t".to_owned(),
        pattern: pattern.to_owned(),
        is_sed: false,
        most: 1,
        offsets: None,
    }
}

#[rstest]
#[case::by_default("rex field=t '(?<a>.)'", rex("(?<a>.)"))]
#[case::said("rex field=t mode=extract '(?<a>.)'", rex("(?<a>.)"))]
#[case::every_option_in_any_order(
    "rex field=t max_match=3 '(?<a>.)' offset_field=o",
    Rex { most: 3, offsets: Some("o".to_owned()), ..rex("(?<a>.)") }
)]
#[case::the_most("rex field=t '(?<a>.)' max_match=10", Rex { most: 10, ..rex("(?<a>.)") })]
#[case::as_many_as_there_may_be("rex field=t '(?<a>.)' max_match=0", Rex { most: 10, ..rex("(?<a>.)") })]
#[case::sed("rex field=t mode=sed 's/a/b/'", Rex { is_sed: true, ..rex("s/a/b/") })]
fn rex_reads_its_options(#[case] text: &str, #[case] expected: Rex) {
    assert_eq!(command(text), Ok(Command::Rex(expected)));
}

fn totals() -> Totals {
    Totals {
        row: Some("Total".to_owned()),
        column: false,
        label_field: None,
        label: "Total".to_owned(),
        fields: Vec::new(),
    }
}

#[rstest]
#[case::rows("addtotals", totals())]
#[case::columns("addcoltotals", Totals { row: None, column: true, ..totals() })]
#[case::everything(
    "addtotals row=true col=true fieldname='s' labelfield='l' label='all' n, p",
    Totals {
        row: Some("s".to_owned()),
        column: true,
        label_field: Some("l".to_owned()),
        label: "all".to_owned(),
        fields: vec!["n".to_owned(), "p".to_owned()],
    }
)]
#[case::no_rows("addtotals n row=false", Totals { row: None, fields: vec!["n".to_owned()], ..totals() })]
fn totals_read_their_options(#[case] text: &str, #[case] expected: Totals) {
    assert_eq!(command(text), Ok(Command::Totals(expected)));
}

#[test]
fn a_trend_is_called_after_its_field() {
    let trend = |is_weighted, points, name: &str| Trend {
        is_weighted,
        points,
        field: "n".to_owned(),
        name: name.to_owned(),
    };

    assert_eq!(
        command("trendline sma(2, n) wma(1, n) as w"),
        Ok(Command::Trendline {
            sort: None,
            trends: vec![trend(false, 2, "n_trendline"), trend(true, 1, "w")],
        })
    );
}

#[rstest]
#[case::every_field("fillnull with n", Fill::All(field("n")))]
#[case::these("fillnull with n in a, b", each(&["a", "b"]))]
#[case::a_value("fillnull value=n", Fill::All(field("n")))]
#[case::a_value_for_these("fillnull value=n a b", each(&["a", "b"]))]
#[case::one_by_one("fillnull using a = n, b = n", each(&["a", "b"]))]
fn fillnull_reads_each_form(#[case] text: &str, #[case] expected: Fill) {
    assert_eq!(command(text), Ok(Command::Fillnull(expected)));
}

fn field(name: &str) -> Expr {
    Expr::Field(name.to_owned())
}

fn each(names: &[&str]) -> Fill {
    Fill::Each(
        names
            .iter()
            .map(|name| ((*name).to_owned(), field("n")))
            .collect(),
    )
}

#[rstest]
#[case::by_default("transpose", 5, "column")]
#[case::both("transpose 10000 column_name='f'", 10_000, "f")]
#[case::the_other_way("transpose column_name='f' 2", 2, "f")]
fn transpose_reads_its_options(#[case] text: &str, #[case] rows: u64, #[case] column: &str) {
    let column = column.to_owned();

    assert_eq!(command(text), Ok(Command::Transpose { rows, column }));
}

fn invalid(kind: &str, details: &str) -> SqlError {
    SqlError {
        status: 400,
        kind: kind.to_owned(),
        reason: "Invalid Query".to_owned(),
        details: details.to_owned(),
    }
}

const ARGUMENT: &str = "IllegalArgumentException";

#[rstest]
#[case::too_many_matches(
    "rex field=t '(?<a>.)' max_match=11",
    invalid(
        ARGUMENT,
        "Rex command max_match value (11) exceeds the configured limit (10). Consider using a smaller max_match value or adjust the plugins.ppl.rex.max_match.limit setting."
    )
)]
#[case::offsets_of_sed(
    "rex field=t mode=sed 's/a/b/' offset_field=o",
    invalid(
        ARGUMENT,
        "Rex command: offset_field cannot be used with mode=sed. The offset_field option is only supported in extract mode."
    )
)]
#[case::a_field_twice(
    "replace 'a' with 'b' in k, k",
    invalid(ARGUMENT, "Duplicate fields [k] in Replace command")
)]
#[case::no_points(
    "trendline sma(0, n)",
    invalid(
        "SyntaxCheckException",
        "Number of trendline data-points must be greater than or equal to 1"
    )
)]
#[case::too_many_rows(
    "transpose 10001",
    invalid(ARGUMENT, "Maximum limit to transpose is 10000")
)]
#[case::no_rows("transpose 0", crate::ppl::illegal("maxRows must be positive"))]
#[case::rex_without_a_pattern("rex field=t", syntax("<EOF>", "source=a | rex field=t"))]
#[case::rex_with_two_patterns(
    "rex field=t 'a' 'b'",
    syntax("'b'", "source=a | rex field=t 'a' 'b'")
)]
#[case::an_option_of_the_other_command(
    "addcoltotals col=true",
    syntax("=", "source=a | addcoltotals col=")
)]
#[case::no_trend("trendline sort n", syntax("<EOF>", "source=a | trendline sort n"))]
#[case::an_open_list("flatten o as (a", syntax("<EOF>", "source=a | flatten o as (a"))]
fn bad_commands_are_refused(#[case] text: &str, #[case] error: SqlError) {
    assert_eq!(command(text), Err(error));
}

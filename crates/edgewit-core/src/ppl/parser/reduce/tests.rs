use rstest::rstest;
use serde_json::json;

use crate::{
    ppl::{
        parser::{Command, parse},
        syntax,
    },
    sql::{
        SqlError,
        expression::{Arith, Expr},
    },
};

fn commands(query: &str) -> Result<Vec<Command>, SqlError> {
    parse(&format!("source=a | {query}")).map(|query| query.commands)
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn eval_reads_each_assignment() {
    let found = commands("eval m = n + 1, u = upper(k)");

    assert_eq!(
        found,
        Ok(vec![Command::Eval(vec![
            (
                "m".to_owned(),
                Expr::Arith(
                    Arith::Add,
                    Box::new(Expr::Field("n".to_owned())),
                    Box::new(Expr::Literal(json!(1)))
                )
            ),
            (
                "u".to_owned(),
                Expr::Call("upper".to_owned(), vec![Expr::Field("k".to_owned())])
            ),
        ])])
    );
}

#[rstest]
#[case::defaults("dedup g", Command::Dedup { count: 1, fields: names(&["g"]), keepempty: false, consecutive: false })]
#[case::options(
    "dedup 2 g, c keepempty=true consecutive=true",
    Command::Dedup { count: 2, fields: names(&["g", "c"]), keepempty: true, consecutive: true }
)]
#[case::top("top c", Command::Top { rare: false, count: 10, fields: names(&["c"]), by: vec![] })]
#[case::top_by("top 1 c, v by g", Command::Top { rare: false, count: 1, fields: names(&["c", "v"]), by: names(&["g"]) })]
#[case::rare("rare c", Command::Top { rare: true, count: 10, fields: names(&["c"]), by: vec![] })]
fn reducing_commands_are_read(#[case] query: &str, #[case] expected: Command) {
    assert_eq!(commands(query), Ok(vec![expected]));
}

#[rstest]
#[case::unknown_function("eval x = nope(k)", syntax("(", "source=a | eval x = nope("))]
#[case::top_options("top c showcount=false", syntax("=", "source=a | top c showcount="))]
fn bad_commands_are_refused(#[case] query: &str, #[case] error: SqlError) {
    assert_eq!(commands(query), Err(error));
}

#[test]
fn dedup_of_none_is_refused() {
    let found = commands("dedup 0 g").map_err(|error| error.details);

    assert_eq!(
        found,
        Err("Number of duplicate events must be greater than 0".to_owned())
    );
}

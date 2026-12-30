use rstest::rstest;

use crate::ppl::{
    command::{Command, Rest},
    illegal,
    parser::parse,
};

#[rstest]
#[case::alone("rest '/_cluster/health'", false, None)]
#[case::double_quotes(r#"REST "/_cluster/health""#, false, None)]
#[case::local("rest '/_cluster/health' local=TRUE", true, None)]
#[case::a_text("rest '/_cluster/health' local='true' count=2", true, Some(2))]
#[case::the_last_of_several(
    "rest '/_cluster/health' local=true count=3 local=false count=0",
    false,
    Some(0)
)]
fn the_health_can_be_asked_for(
    #[case] query: &str,
    #[case] is_local: bool,
    #[case] most: Option<u64>,
) {
    let read = parse(&format!("{query} | head 1")).unwrap();

    let head = Command::Head { count: 1, from: 0 };
    assert_eq!(
        read.commands,
        [Command::Rest(Rest { is_local, most }), head]
    );
    assert_eq!(read.index, "");
}

#[rstest]
#[case::nothing(
    "''",
    "must be a non-empty path. Only the following endpoints are supported: [/_cluster/health]"
)]
#[case::another(
    "'/_cat/indices'",
    "[/_cat/indices] is not allow-listed. Only the following endpoints are supported: [/_cluster/health]"
)]
#[case::less_than_none(
    "'/_cluster/health' count=-1",
    "[/_cluster/health] count must be a non-negative integer, got [-1]"
)]
#[case::a_timeout(
    "'/_cluster/health' timeout='10s'",
    "[/_cluster/health] does not support the timeout argument yet"
)]
#[case::a_number_as_timeout(
    "'/_cluster/health' timeout=10",
    "[/_cluster/health] does not accept arg [timeout]. Allowed args: [local]"
)]
#[case::unknown(
    "'/_cluster/health' level='indices'",
    "[/_cluster/health] does not accept arg [level]. Allowed args: [local]"
)]
#[case::no_boolean(
    "'/_cluster/health' local=1",
    "[/_cluster/health] arg [local] has an unsupported value [1]. Allowed values: [false, true]"
)]
fn other_requests_are_refused(#[case] asked: &str, #[case] why: &str) {
    assert_eq!(
        parse(&format!("rest {asked}")),
        Err(illegal(format!("rest endpoint {why}")))
    );
}

#[rstest]
#[case::no_path("rest")]
#[case::no_quotes("rest /_cluster/health")]
#[case::a_comma("rest '/_cluster/health', local=true")]
#[case::no_value("rest '/_cluster/health' local=")]
#[case::no_number("rest '/_cluster/health' count=x")]
#[case::later("source=a | rest '/_cluster/health'")]
#[case::in_brackets("source=a | append [ rest '/_cluster/health' ]")]
fn it_is_written_one_way(#[case] query: &str) {
    assert_eq!(parse(query).unwrap_err().kind, "SyntaxCheckException");
}

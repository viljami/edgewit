//! Which columns and rows a `_cat` table shows, in which order, and how it is written.

use axum::{body::to_bytes, http::StatusCode};
use rstest::rstest;

use super::*;

const TABLE: Table = Table {
    api: "ships",
    columns: &[
        Column::left("name", "n,ship", "its name"),
        Column::right("crew", "c", "how many are on board"),
        Column::left("class", "k", "").hidden(),
        Column::right("load.now", "l", "cargo now"),
        Column::right("load.then", "l", "cargo then"),
        Column::left("age", "a", "how old it is"),
    ],
};

type Ship = (&'static str, Option<u64>, u64, u64);

const SHIPS: [Ship; 4] = [
    ("reliant", Some(9), 2048, 90_000),
    ("defiant", Some(50), 1536, 1000),
    ("botany bay", None, 0, 0),
    ("excelsior", Some(9), 1023, 1500),
];

fn cell(ship: &Ship, column: &str) -> Option<Cell> {
    let (name, crew, load, age) = *ship;
    Some(match column {
        "name" => name.into(),
        "crew" => Cell::Number(crew?),
        "class" => "x".into(),
        "age" => Cell::Millis(age),
        _ => Cell::Bytes(load),
    })
}

fn pairs(query: &str) -> Vec<(String, String)> {
    let uri: Uri = format!("/?{}", query.replace(' ', "%20")).parse().unwrap();
    axum::extract::Query::try_from_uri(&uri).unwrap().0
}

async fn body(response: Response) -> (StatusCode, String) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn ask(query: &str) -> (StatusCode, String) {
    let answer = TABLE.answer(&pairs(query), &SHIPS, cell);
    body(answer.unwrap_or_else(|refused| refused)).await
}

#[tokio::test]
async fn figures_end_at_the_right_and_nothing_follows_the_last_text() {
    let (_, text) = ask("v").await;
    assert_eq!(
        text,
        "name       crew load.now load.then age\n\
         reliant       9      2kb       2kb 1.5m\n\
         defiant      50    1.5kb     1.5kb 1s\n\
         botany bay            0b        0b 0s\n\
         excelsior     9    1023b     1023b 1.5s\n"
    );
}

#[rstest]
#[case::names("h=crew,name", "crew name\n")]
#[case::unknown_names("h=rank,name,x", "name\n")]
#[case::short_names_as_given("h=c,ship", "c ship\n")]
#[case::hidden("h=class", "class\n")]
#[case::pattern("h=load*,n", "load.now load.then n\n")]
#[case::pattern_of_short_names("h=sh*", "name\n")]
#[case::pattern_for_all("h=*", "name crew class load.now load.then age\n")]
#[case::once("h=c,c,name,na*", "c name\n")]
#[case::end_of_the_list("h=c,", "c\n")]
#[tokio::test]
async fn h_selects_columns(#[case] h: &str, #[case] expected: &str) {
    let answer = TABLE.answer::<Ship>(&pairs(&format!("v&{h}")), &[], cell);
    assert_eq!(body(answer.unwrap()).await.1, expected);
}

#[tokio::test]
async fn a_short_name_of_two_columns_is_the_last() {
    let column = TABLE.column("l").unwrap();
    assert_eq!(column.name, "load.then");
}

#[rstest]
#[case::unsorted("", "reliant defiant botany_bay excelsior")]
#[case::empty("s=", "reliant defiant botany_bay excelsior")]
#[case::text("s=name", "botany_bay defiant excelsior reliant")]
#[case::figures_and_nothing_first("s=c", "botany_bay reliant excelsior defiant")]
#[case::descending("s=crew:desc", "defiant reliant excelsior botany_bay")]
#[case::then("s=crew:desc,name:asc", "defiant excelsior reliant botany_bay")]
#[case::sizes_by_their_bytes("s=load.now&bytes=mb", "botany_bay excelsior defiant reliant")]
#[case::times("s=age:desc", "reliant excelsior defiant botany_bay")]
#[case::the_first_few("s=name&limit=2", "botany_bay defiant")]
#[case::fewer_than_the_limit("s=name&limit=5", "botany_bay defiant excelsior reliant")]
#[case::end_of_the_list("s=name,", "botany_bay defiant excelsior reliant")]
#[case::hidden("s=class,name:desc", "reliant excelsior defiant botany_bay")]
#[tokio::test]
async fn s_sorts_rows(#[case] sort: &str, #[case] expected: &str) {
    let (_, text) = ask(&format!("h=name&{sort}")).await;
    let names: Vec<String> = text.lines().map(|line| line.replace(' ', "_")).collect();
    assert_eq!(names.join(" "), expected);
}

#[rstest]
#[case::unknown_key("s=rank", 500, "Unable to sort by unknown sort key `rank`")]
#[case::unknown_order("s=name:up", 500, "Unable to sort by unknown sort key `name:up`")]
#[case::two_orders(
    "s=name:asc:desc",
    500,
    "Unable to sort by unknown sort key `name:asc`"
)]
#[case::no_limit(
    "limit=0",
    400,
    "Invalid value for 'limit' [0]. Must be a positive integer"
)]
#[case::limit_below_zero(
    "limit=-1",
    400,
    "Invalid value for 'limit' [-1]. Must be a positive integer"
)]
#[case::limit_of_letters("limit=x", 400, "Failed to parse int parameter [limit] with value [x]")]
#[case::time_of_day(
    "ts=x",
    400,
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[tokio::test]
async fn what_is_not_there_is_refused(
    #[case] query: &str,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let (answered, text) = ask(query).await;
    let answer: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(answered.as_u16(), status);
    assert_eq!(answer["error"]["reason"], reason);
}

#[tokio::test]
async fn json_has_the_names_h_gives_and_null_for_nothing() {
    let (_, text) = ask("format=JSON&h=n,c&s=c").await;
    let rows: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(rows[0], serde_json::json!({"n": "botany bay", "c": null}));
    assert_eq!(rows[1], serde_json::json!({"n": "reliant", "c": "9"}));
}

#[tokio::test]
async fn help_lists_every_column() {
    let uri = Uri::from_static("/_cat/ships");
    let asked = |query: &str| TABLE.check(&uri, &pairs(query), &["bytes"]);
    let help = asked("help&h=rank").unwrap().expect("help");
    assert_eq!(
        body(help).await.1,
        "name      | n,ship | its name             \n\
         crew      | c      | how many are on board\n\
         class     | k      |                      \n\
         load.now  | l      | cargo now            \n\
         load.then | l      | cargo then           \n\
         age       | a      | how old it is        \n"
    );
    assert!(asked("help=false&bytes=b").unwrap().is_none());
    assert!(asked("time=ms").unwrap().is_none());
    assert_eq!(asked("tims=ms").unwrap_err().status(), 400);
}

#[rstest]
#[case::zero(0, "0s")]
#[case::millis(150, "150ms")]
#[case::whole_second(1000, "1s")]
#[case::tenths(1500, "1.5s")]
#[case::minutes(120_000, "2m")]
#[case::hours(5_400_000, "1.5h")]
#[case::days(172_800_000, "2d")]
fn a_duration_reads_as_opensearch_time_value_writes_it(#[case] millis: u64, #[case] text: &str) {
    assert_eq!(duration_text(millis), text);
}

#[rstest]
#[case("d", "1")]
#[case("h", "25")]
#[case("m", "1500")]
#[case("s", "90000")]
#[case("ms", "90000000")]
#[case("micros", "90000000000")]
#[case("nanos", "90000000000000")]
#[case("fortnights", "1d")]
fn time_names_the_unit_of_times(#[case] unit: &str, #[case] text: &str) {
    assert_eq!(time_text(90_000_000_000_000, Some(unit)), text);
}

#[rstest]
#[case::nothing(0, "0s")]
#[case::nanos(999, "999nanos")]
#[case::micros(247_950, "247.9micros")]
#[case::whole_micros(541_099, "541micros")]
#[case::millis(1_300_000, "1.3ms")]
#[case::hours(71_280_000_000_000, "19.8h")]
fn a_short_time_shows_its_nanoseconds(#[case] nanos: u64, #[case] text: &str) {
    assert_eq!(nanos_text(nanos), text);
}

#[rstest]
#[case("b", "1688849860263936")]
#[case("k", "1649267441664")]
#[case("mb", "1610612736")]
#[case("g", "1572864")]
#[case("tb", "1536")]
#[case("pb", "1")]
#[case("eb", "1.5pb")]
fn bytes_names_the_unit_of_sizes(#[case] unit: &str, #[case] text: &str) {
    assert_eq!(size_text(3 << 49, Some(unit)), text);
}

#[rstest]
#[case::by_default("v", "epoch timestamp name\n")]
#[case::shown("v&ts=true", "epoch timestamp name\n")]
#[case::left_out("v&ts=false", "name\n")]
#[case::named("v&ts=false&h=epoch,name", "epoch name\n")]
#[tokio::test]
async fn ts_leaves_the_time_of_the_answer_out(#[case] query: &str, #[case] expected: &str) {
    const TIMED: Table = Table {
        api: "times",
        columns: &[
            Column::left("epoch", "t", ""),
            Column::left("timestamp", "ts", ""),
            Column::left("name", "n", ""),
        ],
    };
    let answer = TIMED.answer(&pairs(query), &[] as &[()], |(), _| None);

    let (_, text) = body(answer.unwrap_or_else(|refused| refused)).await;
    assert_eq!(text, expected);
}

/// A figure is written by its unit, which its place in the statistics tells.
#[rstest]
#[case::bytes("merges.total_size", Some(Cell::Bytes(2048)))]
#[case::bytes_of_the_warmer("merges.warmer.total_bytes_sent", Some(Cell::Bytes(2048)))]
#[case::time("flush.total_time", Some(Cell::Millis(2048)))]
#[case::number("flush.total", Some(Cell::Number(2048)))]
#[case::below_zero("seq_no.max", Some("-1".into()))]
#[case::not_there("refresh.total", None)]
#[case::no_column("nope", None)]
fn a_counter_has_its_unit(#[case] name: &str, #[case] expected: Option<Cell>) {
    let stats = json!({
        "merges": {"total_size_in_bytes": 2048, "warmer": {"total_bytes_sent": 2048}},
        "flush": {"total": 2048, "total_time_in_millis": 2048},
        "seq_no": {"max_seq_no": -1},
    });
    assert_eq!(
        super::super::columns::SHARDS.counted(name, &stats),
        expected
    );
}

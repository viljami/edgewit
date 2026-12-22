use rstest::rstest;

use super::Mode;

/// The mode of a request, or OpenSearch's refusal.
#[rstest]
#[case::a_named_document(Mode::Index, true, None, Ok(Mode::Index))]
#[case::a_generated_id(Mode::Index, false, None, Ok(Mode::Create))]
#[case::a_generated_id_to_index(Mode::Index, false, Some("index"), Ok(Mode::Index))]
#[case::create(Mode::Index, true, Some("CREATE"), Ok(Mode::Create))]
#[case::the_create_endpoint(Mode::Create, true, None, Ok(Mode::Create))]
#[case::unknown(
    Mode::Index,
    true,
    Some("foo"),
    Err("opType must be 'create' or 'index', found: [foo]")
)]
#[case::index_on_create(
    Mode::Create,
    true,
    Some("index"),
    Err("opType must be 'create', found: [index]")
)]
fn the_mode_follows_op_type(
    #[case] endpoint: Mode,
    #[case] named: bool,
    #[case] op_type: Option<&str>,
    #[case] expected: Result<Mode, &str>,
) {
    let query: Vec<(String, String)> = op_type
        .iter()
        .map(|value| ("op_type".to_owned(), (*value).to_owned()))
        .collect();

    let mode = Mode::parse(endpoint, named, &query);

    let expected = expected.map_err(str::to_owned);
    let mode = mode.map_err(|error| {
        let reason = &error.body()["error"]["reason"];
        reason.as_str().unwrap_or_default().to_owned()
    });
    assert_eq!(mode, expected);
}

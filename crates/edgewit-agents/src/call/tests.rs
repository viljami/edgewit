use rstest::rstest;

use super::*;

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn tool(parameters: &[(&str, &str)], config: &[(&str, &str)]) -> Tool {
    Tool {
        kind: "SearchIndexTool".to_owned(),
        name: Some("find".to_owned()),
        parameters: Some(params(parameters)),
        config: Some(params(config)),
        ..Tool::default()
    }
}

#[rstest]
#[case::nothing_wanted(&[], &["a", "b", "c"])]
#[case::an_empty_text(&[("selected_tools", "")], &["a", "b", "c"])]
#[case::in_the_order_of_the_request(&[("selected_tools", r#"["c","a"]"#)], &["c", "a"])]
#[case::one_that_there_is_not(&[("selected_tools", r#"["x"]"#)], &[])]
#[case::no_list(&[("selected_tools", "a")], &[])]
fn a_request_can_choose_the_tools(#[case] asked: &[(&str, &str)], #[case] names: &[&str]) {
    let tools = ["a", "b", "c"].map(|kind| Tool {
        kind: kind.to_owned(),
        ..Tool::default()
    });
    let found = selected(&tools, &params(asked));
    let found: Vec<&str> = found.into_iter().map(Tool::name).collect();
    assert_eq!(found, names);
}

#[rstest]
#[case::its_own(&[("index", "a")], &[], &[], &[("index", "a")])]
#[case::a_request_wins(&[("index", "a")], &[], &[("index", "b")], &[("index", "b")])]
#[case::what_is_fixed_wins(&[], &[("index", "c")], &[("index", "b")], &[("index", "c")])]
#[case::for_this_tool(&[], &[], &[("index", "b"), ("find.index", "d")], &[("index", "d")])]
#[case::for_tools_of_its_kind(&[], &[], &[("SearchIndexTool.index", "d")], &[])]
#[case::its_description(&[], &[], &[("find.description", "d")], &[("find.description", "d")])]
fn a_tool_of_a_flow_is_called_with(
    #[case] own: &[(&str, &str)],
    #[case] fixed: &[(&str, &str)],
    #[case] asked: &[(&str, &str)],
    #[case] called: &[(&str, &str)],
) {
    let found = of_request(&tool(own, fixed), &params(asked));
    assert_eq!(found, params(called));
}

#[rstest]
#[case::its_fields(&[], &[], r#"{"index":"a","n":1}"#, "index", Some("a"))]
#[case::a_number_is_text(&[], &[], r#"{"index":"a","n":1}"#, "n", Some("1"))]
#[case::nothing_is_left_out(&[], &[], r#"{"index":null}"#, "index", None)]
#[case::all_of_it(&[], &[], r#"{"index":"a"}"#, "input", Some(r#"{"index":"a"}"#))]
#[case::words(&[], &[], "all of them", "input", Some("all of them"))]
#[case::over_its_own(&[("index", "b")], &[], r#"{"index":"a"}"#, "index", Some("a"))]
#[case::not_over_what_is_fixed(&[], &[("index", "b")], r#"{"index":"a"}"#, "index", Some("b"))]
#[case::for_this_tool(&[("find.index", "c")], &[], "{}", "index", Some("c"))]
#[case::in_its_own_input(&[("input", "q: ${parameters.q}")], &[], r#"{"q":"a"}"#, "input", Some("q: a"))]
#[case::in_an_input_that_is_fixed(&[], &[("input", r#"{"index":"x-${parameters.q}"}"#)], r#"{"q":"a"}"#, "index", Some("x-a"))]
#[case::what_the_chat_has(&[], &[], "{}", "lang", Some("fi"))]
#[case::over_what_the_chat_has(&[], &[], r#"{"lang":"en"}"#, "lang", Some("en"))]
fn a_tool_of_a_model_is_called_with(
    #[case] own: &[(&str, &str)],
    #[case] fixed: &[(&str, &str)],
    #[case] input: &str,
    #[case] name: &str,
    #[case] value: Option<&str>,
) {
    let chat = params(&[("lang", "fi")]);
    let found = of_model(&tool(own, fixed), &chat, input).unwrap();
    assert_eq!(found.get(name).map(String::as_str), value);
}

#[test]
fn an_input_that_leads_back_to_itself_is_refused() {
    let tool = tool(
        &[("input", "${parameters.a}"), ("a", "${parameters.input}")],
        &[],
    );
    assert!(of_model(&tool, &Params::new(), "{}").is_err());
}

#[test]
fn a_model_that_is_a_tool_is_asked_the_input() {
    let tool = tool(&[("prompt", "${parameters.question}")], &[]);
    let chat = params(&[("prompt", "of the chat"), ("question", "first")]);
    let found = of_question(&tool, &chat, "second");
    let wanted = [("prompt", "${parameters.question}"), ("question", "second")];
    assert_eq!(found, params(&wanted));
}

#[rstest]
#[case::as_it_is(None, &[("a", "1")], &[("a", "1")])]
#[case::what_the_input_has(None, &[("input", r#"{"b":2}"#)], &[("input", r#"{"b":2}"#), ("b", "2")])]
#[case::filled_in(None, &[("input", "${parameters.a}"), ("a", "1")], &[("input", "1"), ("a", "1")])]
#[case::only_what_it_needs(Some(r#"["a"]"#), &[("a", "1"), ("b", "2")], &[("a", "1")])]
fn a_tool_reads(
    #[case] required: Option<&str>,
    #[case] given: &[(&str, &str)],
    #[case] found: &[(&str, &str)],
) {
    let mut tool = tool(&[], &[]);
    tool.attributes = required.map(|names| params(&[("required_parameters", names)]));
    assert_eq!(read(&tool, &params(given)), params(found));
}

use rstest::rstest;
use serde_json::json;

use super::*;

fn render(source: &str) -> String {
    let model = json!({"ctx": {
        "name": "a \"b\"\n<&>",
        "n": 12,
        "null": null,
        "off": false,
        "on": true,
        "blank": "",
        "none": [],
        "list": ["x", "y"],
        "hits": [{"id": 1, "tags": ["t"]}, {"id": 2, "name": "own"}],
        "map": {"k": 1.5, "l": [1, 2]},
    }});
    Template::parse(source)
        .unwrap()
        .render(&model, LONGEST)
        .unwrap()
}

#[rstest]
#[case::escaped_as_in_json("{{ctx.name}}", "a \\\"b\\\"\\n<&>")]
#[case::as_it_is("{{{ctx.name}}}!", "a \"b\"\n<&>!")]
#[case::nothing("[{{ctx.null}}{{ctx.zz}}{{zz.y}}]", "[]")]
#[case::object("{{ctx.map}}", "{k=1.5, l=[1, 2]}")]
#[case::each("{{#ctx.hits}}<{{id}}>{{/ctx.hits}}", "<1><2>")]
#[case::json("{{#toJson}}ctx.map{{/toJson}}", r#"{"k":1.5,"l":[1,2]}"#)]
#[case::own_lines(
    "Hosts:\n{{#ctx.list}}\n- {{.}}\n{{/ctx.list}}\nend",
    "Hosts:\n- x\n- y\nend"
)]
#[case::url("{{#url}}{{{ctx.name}}}{{/url}}", "a+%22b%22%0A%3C%26%3E")]
fn a_template_writes(#[case] source: &str, #[case] expected: &str) {
    assert_eq!(render(source), expected);
}

#[test]
fn a_template_that_cannot_be_used_is_refused() {
    let refusal = Template::parse("{{#a}}x").unwrap_err();
    let reason = "Failed to close 'a' tag @[query-template:1] in the template [{{#a}}x]";
    assert_eq!(refusal, Refusal::bad(reason));
}

#[rstest]
#[case::as_long_as_it_may_be("{{ctx.word}}", 4, Ok("abcd"))]
#[case::longer(
    "{{ctx.word}}",
    3,
    Err("the template writes more than 1000000 parts or 3 bytes")
)]
#[case::no_such_entry(
    "{{ctx.list.2}}",
    9,
    Err("Failed to get value for ctx.list.2 @[query-template:1]")
)]
fn a_text_ends_at_the_limit(
    #[case] source: &str,
    #[case] bytes: usize,
    #[case] expected: Result<&str, &str>,
) {
    let model = json!({"ctx": {"list": ["x", "y"], "word": "abcd"}});
    let text = Template::parse(source).unwrap().render(&model, bytes);
    assert_eq!(text.as_deref().map_err(String::as_str), expected);
}

#[test]
fn sections_in_sections_come_to_an_end() {
    let model = json!({"ctx": {"list": ["x", "y"]}});
    let (open, close) = ("{{#ctx.list}}", "{{/ctx.list}}");
    let source = format!("{}{}", open.repeat(50), close.repeat(50));
    assert!(
        Template::parse(&source)
            .unwrap()
            .render(&model, LONGEST)
            .is_err()
    );
}

#[test]
fn a_template_names_its_params_but_not_over_ctx() {
    let script = json!({
        "source": "{{who}}: {{ctx.n}}",
        "lang": MUSTACHE,
        "params": {"who": "ops", "ctx": {"n": 1}},
    });
    let node = edgewit_core::painless::node(&script.to_string()).unwrap();
    let definition = edgewit_core::painless::read(&node).ok().unwrap();
    let template = Template::of(&definition).unwrap();
    let text = template.render(&json!({"ctx": {"n": 12}}), LONGEST);
    assert_eq!(text, Ok("ops: 12".to_owned()));
    assert_eq!(template.script(), script);
}

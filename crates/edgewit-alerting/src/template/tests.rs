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
    Template::parse(source).unwrap().render(&model)
}

#[rstest]
#[case::text("plain { } text", "plain { } text")]
#[case::escaped_as_in_json("{{ctx.name}}", "a \\\"b\\\"\\n<&>")]
#[case::three_braces("{{{ctx.name}}}!", "a \"b\"\n<&>!")]
#[case::ampersand("{{& ctx.name }}", "a \"b\"\n<&>")]
#[case::number("n={{ ctx.n }}.", "n=12.")]
#[case::nothing("[{{ctx.null}}{{ctx.zz}}{{zz.y}}]", "[]")]
#[case::position("{{ctx.list.1}} {{ctx.hits.0.id}}", "y 1")]
#[case::object("{{ctx.map}}", "{k=1.5, l=[1, 2]}")]
#[case::comment("a{{! no }}b", "ab")]
#[case::each("{{#ctx.hits}}<{{id}}>{{/ctx.hits}}", "<1><2>")]
#[case::each_value("{{#ctx.list}}{{.}},{{/ctx.list}}", "x,y,")]
#[case::from_outside("{{#ctx.map}}{{k}}{{ctx.n}}{{/ctx.map}}", "1.512")]
#[case::nested("{{#ctx.hits}}{{id}}{{#tags}}-{{.}}{{/tags}} {{/ctx.hits}}", "1-t 2 ")]
#[case::when_on("{{#ctx.on}}yes{{/ctx.on}}", "yes")]
#[case::when_off("{{#ctx.off}}yes{{/ctx.off}}", "")]
#[case::empty_list("{{#ctx.none}}yes{{/ctx.none}}{{^ctx.none}}no{{/ctx.none}}", "no")]
#[case::empty_text("{{#ctx.blank}}yes{{/ctx.blank}}{{^ctx.blank}}no{{/ctx.blank}}", "no")]
#[case::inverted("{{^ctx.list}}no{{/ctx.list}}{{^ctx.zz}}none{{/ctx.zz}}", "none")]
#[case::json("{{#toJson}}ctx.map{{/toJson}}", r#"{"k":1.5,"l":[1,2]}"#)]
#[case::json_of_nothing("{{#toJson}}ctx.zz{{/toJson}}", "")]
#[case::join("{{#join}}ctx.list{{/join}}", "x,y")]
#[case::join_of_one("{{#join}}ctx.n{{/join}}", "12")]
#[case::own_lines(
    "Hosts:\n{{#ctx.list}}\n- {{.}}\n{{/ctx.list}}\nend",
    "Hosts:\n- x\n- y\nend"
)]
#[case::own_line_with_spaces("a\n  {{! x }}  \nb", "a\nb")]
#[case::value_alone_on_its_line("a\n{{ctx.n}}\nb", "a\n12\nb")]
fn a_template_writes(#[case] source: &str, #[case] expected: &str) {
    assert_eq!(render(source), expected);
}

#[rstest]
#[case::tag("a {{b", "Unclosed tag in the template [a {{b]")]
#[case::three_braces("{{{b}}", "Unclosed tag in the template [{{{b}}]")]
#[case::section("{{#a}}x", "Section [a] is not closed in the template [{{#a}}x]")]
#[case::end(
    "x{{/a}}",
    "Section [a] is closed but not open in the template [x{{/a}}]"
)]
#[case::other_end(
    "{{#a}}{{/b}}",
    "Section [b] is closed but not open in the template [{{#a}}{{/b}}]"
)]
#[case::partial(
    "{{>a}}",
    "Partials and delimiters are not supported by Edgewit in the template [{{>a}}]"
)]
#[case::url(
    "{{#url}}a{{/url}}",
    "[url] is not supported by Edgewit in the template [{{#url}}a{{/url}}]"
)]
fn a_template_that_cannot_be_used_is_refused(#[case] source: &str, #[case] reason: &str) {
    assert_eq!(Template::parse(source), Err(Refusal::bad(reason)));
}

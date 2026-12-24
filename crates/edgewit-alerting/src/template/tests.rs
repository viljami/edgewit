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
        "! note": 1,
        "map": {"k": 1.5, "l": [1, 2]},
    }});
    Template::parse(source)
        .unwrap()
        .render(&model, LONGEST)
        .unwrap()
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
#[case::text_before_it("a {{! x }}\nb", "a \nb")]
#[case::own_line_at_the_end("a\n {{! x }} ", "a\n")]
#[case::comment_with_the_name_of_a_value("{{#ctx}}a{{! note }}b{{/ctx}}", "ab")]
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

/// `inside` in as many sections as `depth`, each over the same list of two.
fn nested(depth: usize, inside: &str) -> String {
    let (open, close) = ("{{#ctx.list}}", "{{/ctx.list}}");
    format!("{}{inside}{}", open.repeat(depth), close.repeat(depth))
}

#[test]
fn sections_can_be_open_up_to_a_limit() {
    let inside = |depth| format!("{}{}", "{{#a}}".repeat(depth), "{{/a}}".repeat(depth));
    assert!(Template::parse(&inside(DEEPEST)).is_ok());
    let refusal = Template::parse(&inside(DEEPEST + 1)).unwrap_err();
    assert!(refusal.reason.starts_with("More than 50 open sections in"));
    let after_another = "{{#a}}{{/a}}".repeat(DEEPEST + 1);
    assert!(Template::parse(&after_another).is_ok());
}

#[rstest]
#[case::as_long_as_it_may_be("abcd", 4, true)]
#[case::longer("abcde", 4, false)]
#[case::a_value("{{ctx.word}}", 3, false)]
#[case::a_value_as_it_is("{{{ctx.word}}}", 3, false)]
#[case::json("{{#toJson}}ctx.list{{/toJson}}", 8, false)]
#[case::entries("{{#join}}ctx.list{{/join}}", 2, false)]
#[case::one_entry("{{#join}}ctx.word{{/join}}", 3, false)]
#[case::when_there_is_nothing("{{^ctx.zz}}abcd{{/ctx.zz}}", 3, false)]
fn a_text_ends_at_the_limit(#[case] source: &str, #[case] most: usize, #[case] fits: bool) {
    let model = json!({"ctx": {"list": ["x", "y"], "word": "abcd"}});
    let text = Template::parse(source).unwrap().render(&model, most);
    let expected = if fits {
        Ok(source.to_owned())
    } else {
        Err(format!(
            "The text of a template is longer than {most} bytes"
        ))
    };
    assert_eq!(text, expected);
}

#[rstest]
#[case::that_write("x")]
#[case::that_write_nothing("")]
fn sections_in_sections_come_to_an_end(#[case] inside: &str) {
    let model = json!({"ctx": {"list": ["x", "y"]}});
    let render = |depth| {
        let template = Template::parse(&nested(depth, inside)).unwrap();
        template.render(&model, LONGEST)
    };
    assert_eq!(render(3), Ok(inside.repeat(8)));
    assert!(render(DEEPEST).is_err());
}

/// Every tag looks for the ends of its line, which took minutes when a template of some megabytes was one line.
#[test]
fn a_long_line_of_tags_is_read_at_once() {
    let source = "{{#a}}{{/a}}".repeat(500_000);
    let start = std::time::Instant::now();
    assert!(Template::parse(&source).is_ok());
    assert!(start.elapsed().as_secs() < 20);
}

//! Every template here was rendered by OpenSearch 3.10.1 with the same values, and the answers are its own.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn model() -> Value {
    json!({
        "s": "a \"q\" \n é</",
        "n": 5,
        "f": 1.5,
        "big": 12_345_678_901_234_567_890_u64,
        "e": 1e10,
        "t": true,
        "no": false,
        "z": 0,
        "nul": null,
        "es": "",
        "l": [
            1,
            "b",
            {
                "x": 2
            }
        ],
        "el": [],
        "o": {
            "a": {
                "b": "deep"
            },
            "x": "in",
            "k": [
                7,
                8
            ]
        },
        "eo": {},
        "u": "a b&c=é/+",
        "ll": [
            [
                1,
                2
            ],
            [
                3
            ]
        ],
        "ps": [
            {
                "n": "x"
            },
            {
                "n": "y",
                "s": "own"
            }
        ],
        "nl": [
            null,
            1,
            "a\"b"
        ],
        "mn": {
            "a": null,
            "b": [
                null
            ]
        },
        "d": [
            1.5,
            1e10,
            0.0001,
            1e300,
            -0.0
        ],
        "c": "\u{1}\u{1f}\u{7f}😀/",
        "many": {
            "key0": 0,
            "key1": 1,
            "key2": 2,
            "key3": 3,
            "key4": 4,
            "key5": 5,
            "key6": 6,
            "key7": 7,
            "key8": 8,
            "key9": 9,
            "key10": 10,
            "key11": 11,
            "key12": 12
        },
        "o.k": "dotted",
        "lm": [
            {
                "q\"": "v"
            }
        ],
        "b1": 10_000_000.0,
        "b2": 123_456_789.123,
        "lo": 9_007_199_254_740_993_i64,
        "": "no name",
        "esc": [
            "<a&b>",
            "x"
        ]
    })
}

fn rendered(source: &str) -> Result<String, IndexError> {
    Template::parse(source, Escape::Json)?.render(&model(), Limits::SEARCH)
}

/// Names, and how values print.
const VALUES: &[(&str, &str)] = &[
    ("{{s}}", "a \\\"q\\\" \\n é</"),
    ("{{{s}}}", "a \"q\" \n é</"),
    ("{{&s}}", "a \"q\" \n é</"),
    ("{{f}}", "1.5"),
    ("{{big}}", "12345678901234567890"),
    ("{{e}}", "1.0E10"),
    ("{{t}}", "true"),
    ("{{no}}", "false"),
    ("{{nul}}", ""),
    ("{{miss}}", ""),
    ("{{l}}", "{0=1, 1=b, 2={x=2}}"),
    ("{{el}}", "{}"),
    ("{{o}}", "{a={b=deep}, x=in, k=[7, 8]}"),
    ("{{eo}}", "{}"),
    ("{{o.a.b}}", "deep"),
    ("{{l.0}}", "1"),
    ("{{l.2.x}}", "2"),
    ("{{l.size}}", "3"),
    ("{{l.x}}", ""),
    ("{{n}}}", "5}"),
    ("{{o.x}}{{o.y}}", "in"),
    ("{{s.length}}", "11"),
    ("{{o.k.1}}", "8"),
    ("{{o.a}}", "{b=deep}"),
    ("{{ps}}", "{0={n=x}, 1={s=own, n=y}}"),
    ("{{ps.0.n}}", "x"),
    ("{{ps.1}}", "{s=own, n=y}"),
    ("{{&miss}}", ""),
    ("{{t.x}}", ""),
    ("{{mn}}", "{a=null, b=[null]}"),
    ("{{mn.a}}|{{mn.a.b}}|{{mn.b}}", "||{0=null}"),
    ("{{d}}", "{0=1.5, 1=1.0E10, 2=1.0E-4, 3=1.0E300, 4=-0.0}"),
    ("{{c}}", "\\u0001\\u001F\u{7f}😀/"),
    (
        "{{many}}",
        "{key1=1, key2=2, key0=0, key5=5, key6=6, key3=3, key4=4, key9=9, key7=7, key8=8, key11=11, key10=10, key12=12}",
    ),
    ("{{o.k}}", "dotted"),
    ("{{lm}}", "{0={q\\\"=v}}"),
    ("{{l.size.x}}", ""),
    ("{{a.b}}", ""),
    ("{ {", "{ {"),
    ("{", "{"),
    ("{{n}}{", "5{"),
    ("é{{n}}é", "é5é"),
    (
        "{{s.length}}{{s.empty}}{{s.isEmpty}}{{s.blank}}{{s.isBlank}}{{s.trim}}{{s.strip}}{{s.toLowerCase}}{{s.toUpperCase}}",
        "11falsefalsefalsefalsea \\\"q\\\" \\n é</a \\\"q\\\" \\n é</a \\\"q\\\" \\n é</A \\\"Q\\\" \\n É</",
    ),
    ("{{es.blank}}{{es.empty}}", "truetrue"),
];

/// Sections, and which values open them.
const SECTIONS: &[(&str, &str)] = &[
    ("{{#t}}y{{/t}}{{^t}}n{{/t}}", "y"),
    ("{{#no}}y{{/no}}{{^no}}n{{/no}}", "n"),
    ("{{#z}}y{{/z}}{{^z}}n{{/z}}", "y"),
    ("{{#es}}y{{/es}}{{^es}}n{{/es}}", "n"),
    ("{{#s}}y{{/s}}", "y"),
    ("{{#el}}y{{/el}}{{^el}}n{{/el}}", "n"),
    ("{{#eo}}y{{/eo}}{{^eo}}n{{/eo}}", "y"),
    ("{{#nul}}y{{/nul}}{{^nul}}n{{/nul}}", "n"),
    ("{{#miss}}y{{/miss}}{{^miss}}n{{/miss}}", "n"),
    ("{{#n}}{{.}}{{/n}}", "5"),
    ("{{#l}}[{{.}}]{{/l}}", "[1][b][{x=2}]"),
    (
        "{{#ps}}{{n}}{{s}}{{^last}},{{/last}}{{/ps}}",
        "xa \\\"q\\\" \\n é</,yown,",
    ),
    ("{{#o}}{{x}}{{n}}{{a.b}}{{/o}}", "in5deep"),
    ("{{#ll}}<{{#.}}{{.}}{{/.}}>{{/ll}}", "<12><3>"),
    ("{{#l}}{{x}}{{/l}}", "2"),
    ("{{#}}x{{/}}", "x"),
    ("{{^}}x{{/}}", ""),
    ("{{^l}}n{{/l}}", ""),
    ("{{n}}{{^n}}{{/n}}", "5"),
    ("{{#t}}{{#t}}d{{/t}}{{/t}}", "d"),
    ("{{#t}}{{n}}{{/t}}", "5"),
    ("{{#o}}{{#x}}{{.}}{{/x}}{{/o}}", "in"),
    ("{{#o.a}}{{b}}{{/o.a}}", "deep"),
    ("{{#ps.0}}{{n}}{{/ps.0}}", "x"),
    ("{{#o.k}}{{.}};{{/o.k}}", "dotted;"),
    ("{{#}}{{.}}{{/}}", "no name"),
    ("{{#s.length}}{{.}}{{/s.length}}", "11"),
    ("{{#esc}}{{.}}{{/esc}}", "<a&b>x"),
    ("{{#o}}{{#a}}{{b}}{{x}}{{/a}}{{/o}}", "deepin"),
    ("{{#o}}{{o.x}}{{/o}}", "in"),
    ("{{#o}}{{a.zz}}{{/o}}", ""),
    ("{{#ps}}{{s}}{{/ps}}", "a \\\"q\\\" \\n é</own"),
    ("{{#t}}{{^t}}{{/t}}{{/t}}!", "!"),
    ("{{#nl}}[{{n}}]{{/nl}}", "[5][5][5]"),
    ("{{#eo}}{{.}}{{/eo}}", "{}"),
];

/// `toJson`, `join` and `url`.
const FUNCTIONS: &[(&str, &str)] = &[
    ("{{#toJson}}l{{/toJson}}", "[1,\"b\",{\"x\":2}]"),
    (
        "{{#toJson}}o{{/toJson}}",
        "{\"a\":{\"b\":\"deep\"},\"x\":\"in\",\"k\":[7,8]}",
    ),
    ("{{#toJson}}s{{/toJson}}", "a \"q\" \n é</"),
    ("{{#toJson}}n{{/toJson}}", "5"),
    ("{{#toJson}}miss{{/toJson}}", ""),
    ("{{#toJson}}o.a{{/toJson}}", "{\"b\":\"deep\"}"),
    ("{{#toJson}}l.2{{/toJson}}", "{\"x\":2}"),
    ("{{#tojson}}l{{/tojson}}", "[1,\"b\",{\"x\":2}]"),
    ("{{#toJson}} l {{/toJson}}", ""),
    ("{{#toJson}}{{l}}{{/toJson}}", ""),
    ("{{#toJson}}nul{{/toJson}}", ""),
    ("{{#toJson}}el{{/toJson}}", "[]"),
    ("{{#join}}l{{/join}}", "1,b,{x=2}"),
    ("{{#join}}s{{/join}}", "s"),
    ("{{#join}}miss{{/join}}", "miss"),
    ("{{#join}}o{{/join}}", "o"),
    (
        "{{#join delimiter='||'}}l{{/join delimiter='||'}}",
        "1||b||{x=2}",
    ),
    (
        "{{#join delimiter=','}}ll{{/join delimiter=','}}",
        "[1, 2],[3]",
    ),
    ("{{#JOIN}}l{{/JOIN}}", "1,b,{x=2}"),
    ("{{#join x}}l{{/join x}}", ""),
    ("{{#ps}}{{#join}}n{{/join}}{{/ps}}", "nn"),
    ("{{#url}}{{u}}{{/url}}", "a+b%26c%3D%C3%A9%2F%2B"),
    ("{{#url}}{{{u}}}{{/url}}", "a+b%26c%3D%C3%A9%2F%2B"),
    ("{{#url}}a b/{{n}}{{/url}}", "a+b%2F5"),
    ("{{#url}}{{#join}}l{{/join}}{{/url}}", "1%2Cb%2C%7Bx%3D2%7D"),
    ("{{#URL}}a b{{/URL}}", "a+b"),
    ("{{#toJson}}nl{{/toJson}}", "[null,1,\"a\\\"b\"]"),
    ("{{#toJson}}mn{{/toJson}}", "{\"a\":null,\"b\":[null]}"),
    (
        "{{#toJson}}d{{/toJson}}",
        "[1.5,1.0E10,1.0E-4,1.0E300,-0.0]",
    ),
    ("{{#join}}d{{/join}}", "1.5,1.0E10,1.0E-4,1.0E300,-0.0"),
    ("{{#toJson}}c{{/toJson}}", "\u{1}\u{1f}\u{7f}😀/"),
    (
        "{{#toJson}}many{{/toJson}}",
        "{\"key1\":1,\"key2\":2,\"key0\":0,\"key5\":5,\"key6\":6,\"key3\":3,\"key4\":4,\"key9\":9,\"key7\":7,\"key8\":8,\"key11\":11,\"key10\":10,\"key12\":12}",
    ),
    ("{{#toJson}}lm{{/toJson}}", "[{\"q\\\"\":\"v\"}]"),
    ("{{#join}}{{s}}{{/join}}", "a \\\"q\\\" \\n é</"),
    ("{{#join}}{{l}}{{/join}}", "{0=1, 1=b, 2={x=2}}"),
    ("{{#l}}{{#toJson}}.{{/toJson}};{{/l}}", "1;b;{\"x\":2};"),
    ("{{#ll}}{{#join}}.{{/join}};{{/ll}}", "1,2;3;"),
    ("{{#toJson}}l{{! c }}{{/toJson}}", ""),
    ("{{#toJson}}{{! c }}l{{/toJson}}", ""),
    ("{{#join}}{{! c }}l{{/join}}", "l"),
    ("{{#url}}{{miss}}{{/url}}", ""),
    (
        "{{#url}}{{#l}}{{.}}/{{/l}}{{/url}}",
        "1%2Fb%2F%7Bx%3D2%7D%2F",
    ),
    ("{{^url}}x{{/url}}", "x"),
    ("{{^join}}l{{/join}}", "l"),
    (
        "{{#join delimiter=','}}l{{/join delimiter=','}}{{#join delimiter=''}}l{{/join delimiter=''}}",
        "1,b,{x=2}1b{x=2}",
    ),
    (
        "{{#join delimiter='\"'}}l{{/join delimiter='\"'}}",
        "1\"b\"{x=2}",
    ),
    ("{{#Join delimiter='-'}}l{{/Join delimiter='-'}}", ""),
    ("{{#toJson }}l{{/ toJson}}", "[1,\"b\",{\"x\":2}]"),
    ("{{^toJson}}l{{/toJson}}", "l"),
    ("{{toJson}}", ""),
    (
        "{{#toJson}}l{{/toJson}}{{#join}}l{{/join}} tail",
        "[1,\"b\",{\"x\":2}]1,b,{x=2} tail",
    ),
];

/// Comments, delimiters, blocks and tags that only look wrong.
const TAGS: &[(&str, &str)] = &[
    ("{{ n }}", "5"),
    ("{{! note }}x", "x"),
    ("{{=<% %>=}}<%n%>{{n}}", "5{{n}}"),
    ("{{=<% %>=}}<%n%><%={{ }}=%>{{n}}", "55"),
    ("{{$p}}x{{/p}}", "x"),
    ("}}", "}}"),
    ("{ {n}}", "{ {n}}"),
    ("  {{#t}}x{{/t}}  ", "  x  "),
    ("{{# t }}y{{/ t }}", "y"),
    ("{{& s }}", "a \"q\" \n é</"),
    ("{{{ n }}}", "5"),
    ("{{n }}", "5"),
    (
        "{{b1}} {{b2}} {{lo}}",
        "1.0E7 1.23456789123E8 9007199254740993",
    ),
    ("{{%x y}}a", "a"),
    ("{{% implicit-iterator}}b", "b"),
    ("{{?p}}x{{/p}}y", "xy"),
    ("{{$p}}x{{/p}}{{$p}}y{{/p}}", "xy"),
    ("{{#t}}x{{/t", "x"),
    ("{{&n", "5"),
    ("{{=| |=}}|n| x", "5 x"),
    ("{{=<< >>=}}<<{n}>> x", "5 x"),
    ("{{=a b", ""),
    ("{{=<% %>=}}<%{n}%>|<%&n%>", "5|5"),
    ("{{#t}}{{=<% %>=}}<%n%><%/t%>{{n}}", "55"),
    ("{{\nn\n}}", "5"),
    (
        "{{o.size}}{{o.isEmpty}}{{l.isEmpty}}{{l.1x}}{{l.+1}}{{l. 1}}",
        "b",
    ),
    ("{{!", ""),
    ("{{!x", ""),
    ("{{ {n} }}", ""),
    ("{{ &n }}", ""),
    ("{{ }}", "no name"),
    ("{{  \t}}", "no name"),
    ("{{n}} }}", "5 }}"),
    ("{{{n}}}}", "5}"),
];

/// Which line ends and spaces stay.
const LINES: &[(&str, &str)] = &[
    ("a{{!\n}}b", "ab"),
    ("a\n{{#t}}\nb\n{{/t}}\nc", "a\nb\nc"),
    ("a\n  {{#t}}  \n b\n  {{/t}}  \nc", "a\n   b\n  c"),
    ("{{#t}}\nb\n{{/t}}", "b\n"),
    ("a\n{{! c }}\nb", "a\n\nb"),
    ("a\n{{n}}\nb", "a\n5\nb"),
    ("a {{#t}}\nb{{/t}}\nc", "a b\nc"),
    ("\r\n{{#t}}\r\nb\r\n{{/t}}\r\n", "\r\nb\r\n"),
    ("{{n}}\n{{n}}\n", "5\n5\n"),
    ("{{#toJson}}\nl\n{{/toJson}}", ""),
    ("{{n}\n}}", ""),
    (
        "{{#url}}*-._~ é😀\n{{/url}}",
        "*-._%7E+%C3%A9%F0%9F%98%80%0A",
    ),
    ("\r\n\n{{n}}\rx", "\r\n\r\n5x"),
    ("a\n\n{{#t}}\n\nb\n\n{{/t}}\n\nc", "a\n\n\nb\n\n\nc"),
    ("{{#t}}\n{{#t}}\nx\n{{/t}}\n{{/t}}\ny", "x\ny"),
    ("{{#l}}\n- {{.}}\n{{/l}}\nend", "- 1\n- b\n- {x=2}\nend"),
    ("a\n {{! c }} \nb", "a\n  \nb"),
    ("{{#t}} {{/t}}\nz", "\nz"),
    ("{{^no}}\n z\n{{/no}}\nq", " z\nq"),
    ("{{#t}}\n  {{n}}\n{{/t}}\n{{#t}}\nq\n{{/t}}\n", "  5\nq\n"),
];

#[rstest]
#[case::values(VALUES)]
#[case::sections(SECTIONS)]
#[case::functions(FUNCTIONS)]
#[case::tags(TAGS)]
#[case::lines(LINES)]
fn a_template_renders_as_in_opensearch(#[case] templates: &[(&str, &str)]) {
    let wrong: Vec<_> = templates
        .iter()
        .map(|&(source, expected)| (source, rendered(source), expected))
        .filter(|(_, found, expected)| found.as_deref() != Ok(*expected))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

mod failures;

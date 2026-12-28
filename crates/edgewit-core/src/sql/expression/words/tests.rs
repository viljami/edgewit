use crate::sql::expression::tests::answers::calls;

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    ("isblank('')", "boolean true"),
    ("isblank(' ')", "boolean true"),
    ("isblank('a')", "boolean false"),
    (
        "isblank(null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("isblank(k)", r#"boolean {"each":[false,true,true]}"#),
    ("isempty('')", "boolean true"),
    ("isempty(' ')", "boolean false"),
    (
        "isempty(null)",
        "IllegalArgumentException: Field [null] not found.",
    ),
    ("isempty(k)", r#"boolean {"each":[false,true,true]}"#),
    ("ispresent(n)", r#"boolean {"each":[true,false,true]}"#),
    ("ispresent(k)", r#"boolean {"each":[true,true,false]}"#),
    (
        "md5('hello')",
        r#"string "5d41402abc4b2a76b9719d911017c592""#,
    ),
    (
        "md5(k)",
        r#"string {"each":["48d6215903dff56238e52e8891380c8f","d41d8cd98f00b204e9800998ecf8427e",null]}"#,
    ),
    (
        "md5(id)",
        "ExpressionEvaluationException: MD5 function expects {[STRING]|[BINARY]}, but got [INTEGER]",
    ),
    (
        "sha1('hello')",
        r#"string "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d""#,
    ),
    (
        "sha2('hello', 256)",
        r#"string "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824""#,
    ),
    (
        "sha2('hello', 224)",
        r#"string "ea09ae9cc6768c50fcee903ed054556e5bfc8347907f12598aa24193""#,
    ),
    (
        "sha2('hello', 384)",
        r#"string "59e1748777448c69de6b800d7a33bbfb9ff1b463e44354c3553bcdb9c666fa90125a3c79f90397bdf5f6a13de828684f""#,
    ),
    (
        "sha2('hello', 512)",
        r#"string "9b71d224bd62f3785d96d46ad3ea3d73319bfbc2890caadae2dff72519673ca72323c3d99ba5c11d7c7acc6e14b8c5da0c4663475c2e5c3adef46f73bcdec043""#,
    ),
    (
        "sha2('hello', 0)",
        "IllegalArgumentException: Unsupported SHA2 algorithm: 0. Only 224, 256, 384, and 512 are supported.",
    ),
    (
        "sha2('hello', 100)",
        "IllegalArgumentException: Unsupported SHA2 algorithm: 100. Only 224, 256, 384, and 512 are supported.",
    ),
    (
        "sha2('hello')",
        "ExpressionEvaluationException: SHA2 function expects {[STRING,INTEGER]}, but got [STRING]",
    ),
    ("regexp_match('hello world', 'w.r')", "boolean true"),
    (
        "regexp_match(k, '^b')",
        r#"boolean {"each":[true,false,null]}"#,
    ),
    ("regexp_replace('hello', 'l+', 'L')", r#"string "heLo""#),
    ("regexp_replace('hello', 'l', 'L')", r#"string "heLLo""#),
    (
        "regexp_replace('hello', '(l)', '<$1>')",
        r#"string "he<l><l>o""#,
    ),
    ("regexp_replace('hello', 'L', 'x')", r#"string "hello""#),
    ("regex_match('hello', 'l')", "boolean true"),
    ("like('hello', 'h%')", "boolean true"),
    ("like('hello', 'H%')", "boolean true"),
    ("like('hello', 'H%', false)", "boolean true"),
    ("ilike('hello', 'H%')", "boolean true"),
    ("k ilike 'B%'", r#"boolean {"each":[true,false,null]}"#),
    ("isblank(tags)", r#"boolean {"each":[false,false,true]}"#),
    ("isempty(tags)", r#"boolean {"each":[false,false,true]}"#),
    ("isempty(ts)", r#"boolean {"each":[false,false,true]}"#),
    (
        "isempty()",
        "ExpressionEvaluationException: IS_EMPTY function expects {[ANY]}, but got []",
    ),
    ("ispresent(tags)", r#"boolean {"each":[true,true,false]}"#),
    (
        "ispresent()",
        "ExpressionEvaluationException: IS_PRESENT function expects {[ANY]}, but got []",
    ),
    (r"isblank('\t')", "boolean false"),
    (
        "sha2('a', '256')",
        "ExpressionEvaluationException: SHA2 function expects {[STRING,INTEGER]}, but got [STRING,STRING]",
    ),
    (
        "sha2(k, 256)",
        r#"string {"each":["16477688c0e00699c6cfa4497a3612d7e83c532062b64b250fed8908128ed548","e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",null]}"#,
    ),
    (
        "sha2('a', 256.0)",
        "ExpressionEvaluationException: SHA2 function expects {[STRING,INTEGER]}, but got [STRING,DOUBLE]",
    ),
    (
        "md5(ip)",
        "ExpressionEvaluationException: MD5 function expects {[STRING]|[BINARY]}, but got [IP]",
    ),
    ("md5('é')", r#"string "66ddcd97cfdeabb2f6fb8a999b4bc76f""#),
    (
        "sha1(5)",
        "ExpressionEvaluationException: SHA1 function expects {[STRING]|[BINARY]}, but got [INTEGER]",
    ),
    ("regexp_match(k, k)", r#"boolean {"each":[true,true,null]}"#),
    (
        "regexp_match(id, '1')",
        "ExpressionEvaluationException: REGEXP_MATCH function expects {[STRING,STRING]}, but got [INTEGER,STRING]",
    ),
    (
        "regexp_match('a', 1)",
        "ExpressionEvaluationException: REGEXP_MATCH function expects {[STRING,STRING]}, but got [STRING,INTEGER]",
    ),
    (
        "regexp_match('a')",
        "ExpressionEvaluationException: REGEXP_MATCH function expects {[STRING,STRING]}, but got [STRING]",
    ),
    (r"regexp_match('a\nb', 'a.b')", "boolean false"),
    ("regexp_match('Hello', '(?i)hel')", "boolean true"),
    (
        r"regexp_replace('hello', '(l)(l)', '$2-\1')",
        r#"string "hel-lo""#,
    ),
    (
        "regexp_replace('hello', '', '-')",
        r#"string "-h-e-l-l-o-""#,
    ),
    (
        "regexp_replace(k, 'l', k)",
        r#"string {"each":["bblueue","",null]}"#,
    ),
    (
        "regexp_replace('hello', 'l')",
        "ExpressionEvaluationException: REPLACE function expects {[STRING,STRING,STRING]}, but got [STRING,STRING]",
    ),
    ("replace('hello', 'l+', 'L')", r#"string "heLo""#),
    (r"replace('hello', '(l)', '<\1>')", r#"string "he<l><l>o""#),
    ("replace('a.b', '.', '-')", r#"string "---""#),
    ("like('hello', 'h%', true)", "boolean true"),
    ("like('Hello', 'h%', true)", "boolean false"),
    ("like('Hello', 'h%', false)", "boolean true"),
    (r"like('h%', 'h\%')", "boolean true"),
    ("ilike('Hello', 'h_llo')", "boolean true"),
    (
        "ilike('a')",
        "ExpressionEvaluationException: ILIKE function expects {[STRING,STRING]}, but got [STRING]",
    ),
    ("'a' ilike 'A'", "boolean true"),
    ("not k ilike 'b%'", r#"boolean {"each":[false,true,null]}"#),
    ("replace('ab', '(a)', 'x1')", r#"string "x1b""#),
    (r"replace('a.b', '\\.', '\\-')", r#"string "a-b""#),
    ("abs(x -> x)", "SemanticCheckException: not read at 3"),
    ("k not ilike 'x'", r#"string {"each":["blue","",null]}"#),
];

#[test]
fn calls_answer_as_in_opensearch() {
    calls(CALLS);
}

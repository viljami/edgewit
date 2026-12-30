//! Every operator between values of every kind, with the answers of OpenSearch 3.10.1 in `tests/answers/matrix.txt`: the
//! declared type and the value of `a` and of `b`, what is done with them, and what each script gives, or `!` and the class of
//! its error. `!verify` stands for scripts that Java refuses because OpenSearch translates them wrongly, which run here.

use super::{deep, run};

const BINARY: [&str; 21] = [
    "+", "-", "*", "/", "%", "<<", ">>", ">>>", "&", "|", "^", "&&", "||", "==", "===", "!=",
    "!==", "<", "<=", ">", ">=",
];

const UNARY: [&str; 12] = [
    "return -a",
    "return +a",
    "return ~a",
    "return !a",
    "return a++",
    "a++; return a",
    "return --a",
    "if (a) { return 1 } return 2",
    "return a instanceof Integer",
    "return a.toString()",
    "return a.hashCode()",
    "return [a].contains(a)",
];

/// What scripts give here and not in OpenSearch: it keeps two equal numbers apart, and cannot compare a number of any
/// type with a truth.
const OTHERWISE: [&str; 5] = [
    "def a = 1.5; def b = 1.5; return a ===",
    "def a = 1.5; def b = 1.5; return a !==",
    "boolean a = true; def b = (short)3; return a ",
    "boolean a = true; def b = 1.5; return a ",
    "boolean b = true; return a ",
];

/// The scripts of a line, after the declarations of their variables.
fn scripts(kind: &str, class: &str) -> Vec<String> {
    match kind {
        "binary" => {
            let scripts = BINARY.iter().map(|sign| format!("return a {sign} b"));
            scripts.collect()
        }
        "assign" => {
            let scripts = BINARY[..11].iter();
            let scripts = scripts.map(|sign| format!("a {sign}= b; return a"));
            scripts.collect()
        }
        "cast" => vec![
            "a = b; return a".to_owned(),
            format!("return ({class})b"),
            "return true ? a : b".to_owned(),
            "return a ?: b".to_owned(),
        ],
        _ => UNARY.map(str::to_owned).to_vec(),
    }
}

/// `IllegalArgumentException` as `illegal_argument`.
fn short(class: &str) -> String {
    let class = class.strip_suffix("Exception").unwrap_or(class);
    let class = class.strip_suffix("Error").unwrap_or(class);
    let mut name = String::from("!");
    for letter in class.chars() {
        if letter.is_uppercase() && name.len() > 1 {
            name.push('_');
        }
        name.extend(letter.to_lowercase());
    }
    name
}

#[test]
fn operators_answer_as_in_opensearch() {
    deep(|| {
        let mut wrong = Vec::new();
        for line in include_str!("answers/matrix.txt").lines() {
            let mut parts = line.split(" | ");
            let (one, two, kind) = (parts.next(), parts.next(), parts.next());
            let (one, two, kind) = (one.unwrap(), two.unwrap_or_default(), kind.unwrap());
            let (class, value) = one.split_once(' ').unwrap();
            let mut declared = format!("{class} a = {value}; ");
            if let Some((class, value)) = two.split_once(' ') {
                declared = format!("{declared}{class} b = {value}; ");
            }
            for (script, expected) in scripts(kind, class).iter().zip(parts) {
                let script = declared.clone() + script;
                let answer = run(&script).unwrap_or_else(|report| short(report.fault.class));
                let is_known = OTHERWISE.iter().any(|part| script.contains(part))
                    && matches!(answer.as_str(), "true" | "false");
                if answer != expected && expected != "!verify" && !is_known {
                    wrong.push(format!("{script} => {expected}, not {answer}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}: {}", wrong.len(), wrong.join("\n"));
    });
}

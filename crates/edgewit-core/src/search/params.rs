//! The parameters of `combined_fields`, of `more_like_this` and of the rules of `intervals`, read as OpenSearch's object parsers read them.

use std::str::FromStr;

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node, Pos},
};

/// The parameters of the rule `name`.
pub fn object<'a>(name: &str, body: &'a Node) -> Result<&'a [Field], IndexError> {
    body.fields().ok_or_else(|| {
        let what = format!("Expected START_OBJECT but was: {}", body.token());
        IndexError::x_content(body.pos, name, &what, None)
    })
}

/// A text.
pub fn string(rule: &str, param: &Field) -> Result<String, IndexError> {
    match &param.value.kind {
        Kind::String(text) => Ok(text.clone()),
        _ => Err(refused(rule, param)),
    }
}

/// A whole number, or a text of one. As in OpenSearch, a fraction loses what is after the point.
pub fn whole(rule: &str, param: &Field) -> Result<i32, IndexError> {
    let (Kind::Number(_) | Kind::String(_)) = &param.value.kind else {
        return Err(refused(rule, param));
    };
    number(&param.value).map_err(|why| failed(rule, param, why))
}

/// What Java's `intValue` or `longValue` makes of a number, or of a text of one.
pub fn number<T: FromStr>(node: &Node) -> Result<T, IndexError> {
    let text = node.as_text();
    let number = text
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite());
    let cut = number.and_then(|number| format!("{:.0}", number.trunc()).parse().ok());
    cut.ok_or_else(|| IndexError::number_format(&text).read_at(node.pos))
}

/// `true` or `false`, also as text.
pub fn flag(rule: &str, param: &Field) -> Result<bool, IndexError> {
    match &param.value.kind {
        Kind::Bool(flag) => Ok(*flag),
        Kind::String(text) => match text.as_str() {
            "true" => Ok(true),
            "false" | "" => Ok(false),
            other => Err(failed(rule, param, not_a_flag(other))),
        },
        _ => Err(refused(rule, param)),
    }
}

/// OpenSearch's error for `text`, which is neither `true` nor `false`.
pub fn not_a_flag(text: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "Failed to parse value [{text}] as only [true] or [false] are allowed."
    ))
}

/// A value that is no object and no list, as text.
///
/// # Errors
///
/// `illegal_state_exception` for one that is, and for `null`.
pub fn text(node: &Node) -> Result<String, IndexError> {
    match node.kind {
        Kind::Null | Kind::Array(_) | Kind::Object(_) => {
            let Pos { line, col } = node.pos;
            let why = format!("Can't get text on a {} at {line}:{col}", node.token());
            Err(IndexError::of(ErrorKind::IllegalStateException, why).read_at(node.pos))
        }
        _ => Ok(node.as_text()),
    }
}

/// One of a list of texts.
pub fn item(item: &Node) -> Result<String, IndexError> {
    if let Kind::Array(_) = item.kind {
        let why = format!("expected value but got [{}]", item.token());
        return Err(IndexError::of(ErrorKind::IllegalStateException, why));
    }
    text(item)
}

/// OpenSearch's error for a value that is not of the kind that `param` takes.
pub fn refused(rule: &str, param: &Field) -> IndexError {
    let what = format!(
        "{} doesn't support values of type: {}",
        param.name,
        param.value.token()
    );
    IndexError::x_content(param.value.pos, rule, &what, None)
}

/// OpenSearch's error for a value that `why` cannot be read.
pub fn failed(rule: &str, param: &Field, why: IndexError) -> IndexError {
    let what = format!("failed to parse field [{}]", param.name);
    IndexError::x_content(param.value.pos, rule, &what, Some(why))
}

/// The value of a parameter that `rule` cannot do without.
pub fn required<T>(value: Option<T>, name: &str) -> Result<T, IndexError> {
    value.ok_or_else(|| IndexError::illegal_argument(format!("Required [{name}]")))
}

/// OpenSearch's error for parameters that are well read, but go to no `rule`.
pub fn unbuilt(rule: &str, why: IndexError) -> IndexError {
    let what = format!("Failed to build [{rule}] after last required field arrived");
    IndexError::of(ErrorKind::XContentParseException, what).with_caused_by(why)
}

pub fn expected(wanted: &str, found: &str, node: &Node) -> IndexError {
    IndexError::parsing(format!("Expected [{wanted}] but got [{found}]"), node.pos)
}

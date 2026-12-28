//! `foreach` (ADR 0416): an `eval` for each of several fields, with `<<FIELD>>` for the name of each, or for each value of a
//! list, with `<<ITEM>>` for the value and `<<ITER>>` for its place.

use serde_json::{Map, Value};

use super::{Table, together::widened};
use crate::{
    breaker,
    mapping::FieldType,
    ppl::{
        command::{Foreach, Over},
        refused,
    },
    sql::{
        SqlError,
        expression::{Bound, Context, Dialect, Expr, Join, bind_each, doc::Doc},
        kind::Kind,
        memory,
    },
};

const ITEM: &str = "<<ITEM>>";
const ITER: &str = "<<ITER>>";

/// What a placeholder stands for.
#[derive(Debug, Clone, PartialEq)]
enum Stands {
    Field(String),
    Text(String),
}

impl Stands {
    fn text(&self) -> &str {
        match self {
            Self::Field(text) | Self::Text(text) => text,
        }
    }
}

/// The placeholders of one field, without their `<<` and `>>`, and the names that stand for them alone.
#[derive(Debug, Default)]
struct Names {
    placeholders: Vec<(String, Stands)>,
    alone: Vec<(String, Stands)>,
}

impl Names {
    /// `name` stands for `stands`, and so does its other name of `foreach`.
    fn put(&mut self, foreach: &Foreach, name: &str, stands: Stands) {
        for (known, other) in &foreach.names {
            if known == name {
                self.placeholders.push((other.clone(), stands.clone()));
                self.alone.push((other.clone(), stands.clone()));
            }
        }
        self.placeholders.push((name.to_owned(), stands));
    }

    /// `text` with what stands for each placeholder in it, the last one of a name counting.
    fn written(&self, text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once("<<") {
            out.push_str(before);
            let known = after.split_once(">>").and_then(|(name, after)| {
                let stands = found(&self.placeholders, name)?;
                Some((stands.text(), after))
            });
            if let Some((text, after)) = known {
                out.push_str(text);
                rest = after;
            } else {
                out.push_str("<<");
                rest = after;
            }
        }
        out + rest
    }

    fn put_into(&self, expr: &Expr) -> Expr {
        expr.replaced(&|part| match part {
            Expr::Field(name) => {
                let stands = match placeholder(name) {
                    Some(name) => found(&self.placeholders, name),
                    None => found(&self.alone, name),
                };
                Some(match stands {
                    Some(Stands::Field(name)) => Expr::Field(name.clone()),
                    Some(Stands::Text(text)) => Expr::Literal(text.clone().into()),
                    None => Expr::Field(self.written(name)),
                })
            }
            Expr::Literal(Value::String(text)) => Some(Expr::Literal(self.written(text).into())),
            _ => None,
        })
    }
}

fn found<'a>(names: &'a [(String, Stands)], name: &str) -> Option<&'a Stands> {
    let mut names = names.iter().rev();
    let (_, stands) = names.find(|(known, _)| known.eq_ignore_ascii_case(name))?;
    Some(stands)
}

/// `X` of `<<X>>`.
fn placeholder(name: &str) -> Option<&str> {
    let inner = name.strip_prefix("<<")?.strip_suffix(">>")?;
    (!inner.contains("<<")).then_some(inner)
}

/// The error of a placeholder that nothing stands for, but `own`.
fn unresolved(expr: &Expr, own: &[&str]) -> Result<(), SqlError> {
    let mut names = Vec::new();
    expr.fields(&mut names);
    let left = names
        .iter()
        .find(|name| placeholder(name).is_some() && !own.contains(&name.as_str()));
    match left {
        Some(name) => Err(refused(
            "SemanticCheckException",
            format!("Unresolved foreach placeholder {name}"),
        )),
        None => Ok(()),
    }
}

/// What each `*` of `pattern` stands for in `name`, as little as it can be; `None` where it does not match.
fn segments<'a>(pattern: &str, name: &'a str) -> Option<Vec<&'a str>> {
    let mut parts: Vec<&str> = pattern.split('*').collect();
    let last = parts.pop().filter(|_| !parts.is_empty());
    let Some(last) = last else {
        return (pattern == name).then(Vec::new);
    };
    let mut rest = name.strip_prefix(parts.first()?)?.strip_suffix(last)?;
    let mut found = Vec::new();
    for part in parts.into_iter().skip(1) {
        let (segment, after) = rest.split_once(part)?;
        found.push(segment);
        rest = after;
    }
    found.push(rest);
    Some(found)
}

/// What a list or a JSON text gives.
enum Values {
    List,
    /// Its values as numbers, or as texts.
    Json {
        are_numbers: bool,
    },
}

impl Table {
    pub(super) fn foreach(self, foreach: &Foreach) -> Result<Self, SqlError> {
        let (expr, is_list, is_json) = match &foreach.over {
            Over::Fields(patterns) => return self.each_field(foreach, patterns),
            Over::List(expr) => (Some(expr.clone()), true, false),
            Over::Json(expr) => (Some(expr.clone()), false, true),
            Over::Any(Some(expr)) => (Some(expr.clone()), true, true),
            Over::Any(None) => {
                let mut columns = self.columns.iter();
                let list = columns.find(|column| column.kind.core() == "ARRAY");
                let list = list.map(|column| Expr::Field(column.name.clone()));
                (list, true, true)
            }
        };
        let Some(expr) = expr else {
            return Err(refused(
                "SemanticCheckException",
                "foreach auto_collections mode requires a multivalue field or JSON array",
            ));
        };
        let list = self.bound(&expr)?;
        let is_native = list.kind.core() == "ARRAY";
        if !(if is_native { is_list } else { is_json }) {
            return Ok(self);
        }
        self.each_value_of(foreach, &expr, &list)
    }

    fn each_field(mut self, foreach: &Foreach, patterns: &[String]) -> Result<Self, SqlError> {
        let mut fields: Vec<String> = Vec::new();
        for pattern in patterns {
            let shown = if pattern.contains('*') {
                &self.columns
            } else {
                &self.available
            };
            for field in shown {
                if segments(pattern, &field.name).is_some() && !fields.contains(&field.name) {
                    fields.push(field.name.clone());
                }
            }
        }
        // Names count less than patterns.
        let mut ordered: Vec<&String> = patterns.iter().collect();
        ordered.sort_by_key(|pattern| pattern.contains('*'));
        for field in fields {
            let mut names = Names::default();
            names.put(foreach, "FIELD", Stands::Field(field.clone()));
            for pattern in &ordered {
                let Some(segments) = segments(pattern, &field) else {
                    continue;
                };
                names.put(foreach, "MATCHSTR", Stands::Text(segments.concat()));
                for (at, segment) in segments.iter().enumerate() {
                    let stands = Stands::Text((*segment).to_owned());
                    names.put(foreach, &format!("MATCHSEG{}", at + 1), stands);
                }
            }
            for (target, expr) in &foreach.eval {
                let expr = names.put_into(expr);
                unresolved(&expr, &[])?;
                self = self.eval(&[(names.written(target), expr)])?;
            }
        }
        Ok(self)
    }

    /// Computes with every value of `list`, one after another: each result is what the next one starts from.
    fn each_value_of(
        mut self,
        foreach: &Foreach,
        written: &Expr,
        list: &Bound,
    ) -> Result<Self, SqlError> {
        let mut names = Names::default();
        for (name, place) in [("ITEM", ITEM), ("ITER", ITER)] {
            names.put(foreach, name, Stands::Field(place.to_owned()));
        }
        let mut eval: Vec<(&String, Expr)> = Vec::new();
        for (target, expr) in &foreach.eval {
            let expr = names.put_into(expr);
            unresolved(&expr, &[ITEM, ITER])?;
            eval.push((target, expr));
        }
        let mut kinds: Vec<(&String, Kind)> = Vec::new();
        for (target, _) in &eval {
            let kind = self.field(target)?.kind;
            if kinds.iter().all(|(known, _)| known != target) {
                kinds.push((target, kind));
            }
        }
        let before = kinds.clone();
        let values = if list.kind.core() == "ARRAY" {
            Values::List
        } else {
            let are_numbers = match written {
                Expr::Literal(Value::String(text)) => literal_numbers(text)?,
                Expr::Call(name, args) if name == "json_array" => self.call_numbers(args)?,
                _ => eval.iter().any(|(_, expr)| self.counts_with_item(expr)),
            };
            Values::Json { are_numbers }
        };
        let item: Kind = match values {
            Values::List => list.kind.element(),
            Values::Json { are_numbers: true } => FieldType::Double.into(),
            Values::Json { .. } => FieldType::Keyword.into(),
        };
        // The type of what comes out may be wider than that of what goes in: then it goes in again.
        self.typed(&eval, &item, &mut kinds)?;
        let steps = self.typed(&eval, &item, &mut kinds)?;
        let context = Context::new(Dialect::Ppl);
        for row in &mut self.rows {
            let of_row = |name: &str| row.get(name).cloned().unwrap_or(Value::Null);
            let items = items_of(&values, list.evaluate(&context, &of_row)?);
            let mut state: Map<String, Value> = Map::new();
            for ((target, from), (_, to)) in before.iter().zip(&kinds) {
                let value = items.as_ref().map(|_| widened(of_row(target), from, to));
                state.insert((*target).clone(), value.unwrap_or_default());
            }
            for (at, item) in items.into_iter().flatten().enumerate() {
                memory::check(Dialect::Ppl)?;
                for ((target, _), step) in eval.iter().zip(&steps) {
                    let value = step.evaluate(&context, &|name| match name {
                        ITEM => item.clone(),
                        ITER => at.into(),
                        name => state.get(name).cloned().unwrap_or_else(|| of_row(name)),
                    })?;
                    context
                        .room(breaker::size_of(&value))
                        .map_err(|bad| bad.error(Dialect::Ppl))?;
                    state.insert((*target).clone(), value);
                }
            }
            row.extend(state);
        }
        for (target, kind) in kinds {
            self.set(target, kind);
        }
        Ok(self)
    }

    /// The expressions typed for values of the type `item`, and `kinds` of what they give.
    fn typed(
        &self,
        eval: &[(&String, Expr)],
        item: &Kind,
        kinds: &mut [(&String, Kind)],
    ) -> Result<Vec<Bound>, SqlError> {
        let mut steps = Vec::new();
        for (target, expr) in eval {
            let bound = bind_each(expr, &|name| match name {
                ITEM => Ok(item.clone()),
                ITER => Ok(FieldType::Integer.into()),
                name => {
                    let own = kinds.iter().find(|(known, _)| *known == name);
                    own.map_or_else(
                        || self.field(name).map(|found| found.kind),
                        |(_, kind)| Ok(kind.clone()),
                    )
                }
            })?;
            if bound.kind != Kind::Undefined
                && let Some((_, kind)) = kinds.iter_mut().find(|(known, _)| known == target)
            {
                kind.clone_from(&bound.kind);
            }
            steps.push(bound);
        }
        Ok(steps)
    }

    /// Whether the arguments of a `json_array` are numbers.
    fn call_numbers(&self, args: &[Expr]) -> Result<bool, SqlError> {
        let mut found = (false, false);
        for arg in args {
            let kind = self.bound(arg)?.kind;
            found.0 |= kind.rank().is_some();
            found.1 |= kind.is_string();
        }
        consistent(found)
    }

    /// Whether `expr` computes with the value, or compares it with a number.
    fn counts_with_item(&self, expr: &Expr) -> bool {
        let has = |part: &Expr| {
            let mut names = Vec::new();
            part.fields(&mut names);
            names.iter().any(|name| name == ITEM)
        };
        let is_number = |part: &Expr| {
            self.bound(part)
                .is_ok_and(|bound| bound.kind.rank().is_some())
        };
        match expr {
            Expr::Negate(inner) => has(inner),
            Expr::Arith(_, left, right) => has(left) || has(right),
            Expr::Compare(_, left, right) => {
                has(left) && is_number(right) || has(right) && is_number(left)
            }
            Expr::Join(Join::And | Join::Or | Join::Xor, left, right) => {
                self.counts_with_item(left) || self.counts_with_item(right)
            }
            Expr::Case(case) => {
                let whens = case.whens.iter().flat_map(|(when, then)| [when, then]);
                let mut parts = whens.chain(&case.otherwise);
                parts.any(|part| self.counts_with_item(part))
            }
            Expr::Call(_, args) => args.iter().any(|arg| self.counts_with_item(arg)),
            _ => false,
        }
    }
}

/// Whether values are numbers, of which some may be `are.0` and some texts, `are.1`.
fn consistent(are: (bool, bool)) -> Result<bool, SqlError> {
    match are {
        (true, true) => Err(refused(
            "SemanticCheckException",
            "foreach json_array elements must be consistently strings or numbers",
        )),
        (are_numbers, _) => Ok(are_numbers),
    }
}

fn literal_numbers(text: &str) -> Result<bool, SqlError> {
    let Some(Doc::List(items)) = Doc::whole(text) else {
        return Ok(false);
    };
    let mut found = (false, false);
    for item in items {
        match item {
            Doc::Null => {}
            Doc::Number(_) => found.0 = true,
            _ => found.1 = true,
        }
    }
    consistent(found)
}

/// The values of a list or of a JSON text, none for a text that is no list, `None` for `NULL`.
fn items_of(values: &Values, list: Value) -> Option<Vec<Value>> {
    let are_numbers = match values {
        Values::List => {
            return match list {
                Value::Array(items) => Some(items),
                _ => None,
            };
        }
        Values::Json { are_numbers } => *are_numbers,
    };
    let text = match list {
        Value::Null => return None,
        Value::String(text) => text,
        other => other.to_string(),
    };
    let Some(Doc::List(items)) = Doc::whole(&text) else {
        return Some(Vec::new());
    };
    let items = items.into_iter().map(|item| match (item, are_numbers) {
        (Doc::Number(number), true) => number.as_f64().into(),
        (Doc::Text(text), true) => crate::java_number::parse_double(&text).into(),
        (_, true) => Value::Null,
        (Doc::Text(text), false) => text.into(),
        (item, false) => item.to_string().into(),
    });
    Some(items.collect())
}

#[cfg(test)]
mod tests;

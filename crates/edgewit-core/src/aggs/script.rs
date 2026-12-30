//! Small scripts without Painless (M11, ADR 0148): the `expression`s of `bucket_script` and `bucket_selector`, a `terms_set`'s, and
//! the conditions of monitors. They have expressions over `params`, with `if` and `return`; anything else is refused when it is
//! read. A monitor's [`Condition`] (ADR 0195) is one over `ctx`, with texts and variables too.

use std::collections::HashMap;

pub use condition::Condition;
pub use document::DocScript;
pub use each::Loop;
pub use eval::{Failure, Val};
use parse::Parser;
use path::Step;

use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    painless::{self, Definition},
};

/// A script: its text, what it does, and the `params` the request gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub source: String,
    pub lang: Lang,
    pub params: HashMap<String, Val>,
    pub expr: Expr,
}

/// `painless`, whose integers divide to integers, or `expression`, where every value is a double.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Painless,
    Expression,
}

impl Lang {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Painless => "painless",
            Self::Expression => "expression",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Literal(Val),
    Param(String),
    /// A place in `ctx`, or in `doc`.
    Ctx(Vec<Step>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    /// `condition ? then : otherwise`, which an `if` becomes too.
    Choice(Box<Expr>, Box<Expr>, Box<Expr>),
    /// A loop, which only a monitor's [`Condition`] has.
    Each(Box<Loop>),
    /// A `Math` function.
    Math(&'static str, Vec<Expr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

/// The script of a `script` value: its text, or an object with `source` (or `inline`), `lang` and `params`, whose source
/// `understood` reads.
///
/// # Errors
///
/// `illegal_argument_exception` for another language, a param that is no number, boolean or null, and a script outside
/// the subset.
fn read(
    agg: &str,
    node: &Node,
    understood: impl Fn(&str, Lang) -> Option<Expr>,
) -> Result<Script, IndexError> {
    let mut params = HashMap::new();
    let mut lang = Lang::Painless;
    let source = match &node.kind {
        Kind::String(text) => text.clone(),
        Kind::Object(fields) => {
            let mut source = None;
            for field in fields {
                match (field.name.as_str(), &field.value.kind) {
                    ("source" | "inline", Kind::String(text)) => source = Some(text.clone()),
                    ("lang", Kind::String(name)) if name == "painless" => {}
                    ("lang", Kind::String(name)) if name == "expression" => lang = Lang::Expression,
                    ("params", Kind::Object(values)) => {
                        for value in values {
                            let param = Val::read(&value.value).ok_or_else(|| {
                                refused(agg, "a param that is no number, boolean or null")
                            })?;
                            params.insert(value.name.clone(), param);
                        }
                    }
                    (name, _) => return Err(refused(agg, &format!("[{name}] in a script"))),
                }
            }
            source.ok_or_else(|| refused(agg, "a script without [source]"))?
        }
        _ => return Err(refused(agg, "this script")),
    };
    let expr =
        understood(&source, lang).ok_or_else(|| refused(agg, &format!("the script [{source}]")))?;
    Ok(Script {
        source,
        lang,
        params,
        expr,
    })
}

fn refused(agg: &str, what: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "{what} of [{agg}] is not supported by Edgewit: scripts may use params, numbers, arithmetic, comparisons, \
         && || ! ?:, if, return, and Math functions"
    ))
}

/// As OpenSearch's `Script.toString` writes it.
impl std::fmt::Display for Script {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (lang, source) = (self.lang.name(), &self.source);
        write!(
            f,
            "Script{{type=inline, lang='{lang}', idOrCode='{source}', options={{}}, params={{"
        )?;
        let mut params: Vec<_> = self.params.iter().collect();
        params.sort_unstable_by_key(|(name, _)| *name);
        for (at, (name, value)) in params.into_iter().enumerate() {
            let comma = if at == 0 { "" } else { ", " };
            write!(f, "{comma}{name}={value}")?;
        }
        f.write_str("}}")
    }
}

impl Script {
    /// The painless script `source` without params of its own; `None` when it is outside what Edgewit runs.
    #[must_use]
    pub fn painless(source: &str) -> Option<Self> {
        let lang = Lang::Painless;
        Some(Self {
            source: source.to_owned(),
            lang,
            params: HashMap::new(),
            expr: Parser::new(source, lang).script()?,
        })
    }

    /// The script of `definition`, which is an `expression`.
    ///
    /// # Errors
    ///
    /// Those of [`Definition::text`]; `illegal_argument_exception` for a param that is no number, boolean or null, and for a
    /// script outside the subset.
    pub fn expression(definition: &Definition) -> Result<Self, IndexError> {
        let lang = Lang::Expression;
        let (source, name) = definition.text()?;
        let params = painless::node(definition.params())?;
        let params = params.fields().unwrap_or_default().iter();
        let params = params.map(|param| Some((param.name.clone(), Val::read(&param.value)?)));
        let params: Option<_> = params.collect();
        Ok(Self {
            source: name.to_owned(),
            lang,
            params: params.ok_or_else(|| {
                refused(lang.name(), "a param that is no number, boolean or null")
            })?,
            expr: Parser::new(source, lang)
                .script()
                .ok_or_else(|| refused(lang.name(), &format!("the script [{source}]")))?,
        })
    }

    /// The script's value with `vars` added to its params.
    ///
    /// # Errors
    ///
    /// Why the script stopped, such as arithmetic on a param without a value.
    pub fn run(&self, vars: Vec<(String, Val)>) -> Result<Val, Failure> {
        let mut params = self.params.clone();
        params.extend(vars);
        eval::Scope {
            params: &params,
            lang: self.lang,
            ctx: &serde_json::Value::Null,
            entry: None,
            budget: &each::Budget::default(),
        }
        .eval(&self.expr)
    }
}

mod condition;
mod document;
mod each;
mod eval;
mod parse;
mod path;

#[cfg(test)]
mod tests;

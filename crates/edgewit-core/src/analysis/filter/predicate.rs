//! `predicate_token_filter`: a script chooses among the words of a text (ADR 0494), OpenSearch's `AnalysisPredicateScript`.

use std::time::Instant;

use edgewit_painless::{
    classes::facts::TOKEN,
    value::{Object, Value},
};

use crate::{
    analysis::{
        offsets::Counter,
        params::Params,
        token::{Token, Tokens},
    },
    error::IndexError,
    painless::{Compiled, For},
};

/// The script that takes a word or does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Predicate(Compiled);

impl Predicate {
    /// The script of the filter that `params` define as `name`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for no script, a stored one, and one that it cannot compile.
    pub fn define(name: &str, params: &Params) -> Result<Self, IndexError> {
        let definition = params.script("script")?;
        if definition.is_stored() {
            return Err(IndexError::illegal_argument(format!(
                "Cannot use stored scripts in tokenfilter [{name}]"
            )));
        }
        Compiled::new(definition, For::Token).map(Self)
    }

    /// Starts with the words of `text`.
    pub(super) fn of<'a>(&'a self, text: &'a str) -> Choice<'a> {
        Choice {
            script: &self.0,
            text,
            units: Counter::default(),
            before: None,
            started: Instant::now(),
        }
    }

    /// Takes out the words that the script does not take.
    pub(super) fn keep(&self, tokens: &mut Tokens<'_>) {
        let mut choice = self.of(tokens.text);
        let mut kept = Vec::with_capacity(tokens.list.len());
        for token in std::mem::take(&mut tokens.list) {
            match choice.takes(&token) {
                Ok(true) => kept.push(token),
                Ok(false) => {}
                Err(why) => {
                    tokens.refused = Some(why);
                    break;
                }
            }
        }
        tokens.list = kept;
    }
}

/// The script on its way through the words of one text.
pub(super) struct Choice<'a> {
    script: &'a Compiled,
    text: &'a str,
    units: Counter,
    /// The position of the last word.
    before: Option<u32>,
    started: Instant,
}

impl Choice<'_> {
    /// Whether the script takes `token`, the next word.
    ///
    /// # Errors
    ///
    /// What the script throws, and the limit of the time for all the words of a text together.
    pub(super) fn takes(&mut self, token: &Token) -> Result<bool, IndexError> {
        let step = match self.before.replace(token.position) {
            Some(before) => token.position - before,
            None => token.position + 1,
        };
        let int = |number: usize| Value::Int(i32::try_from(number).unwrap_or(i32::MAX));
        let place = |number: u32| Value::Int(i32::try_from(number).unwrap_or(i32::MAX));
        let facts = vec![
            Value::object(Object::Letters(token.text.as_str().into())),
            place(token.position),
            place(step),
            place(token.length),
            int(self.units.unit(self.text, token.start)),
            int(self.units.unit(self.text, token.end)),
            Value::text(token.kind),
            Value::Bool(token.keyword),
        ];
        let given = vec![Value::object(Object::Facts(TOKEN, facts))];
        let answer = self.script.run(given, self.started)?;
        Ok(matches!(answer, Value::Bool(true)))
    }
}

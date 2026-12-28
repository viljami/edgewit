//! `patterns message [by host] [method=simple_pattern|brain] [mode=label|aggregation] [pattern='[0-9]+'] [new_field='p']
//! [max_sample_count=10] [buffer_limit=100000] [show_numbered_token=false] [variable_count_threshold=5]
//! [frequency_threshold_percentage=0.3]` (ADR 0417).

use super::{Command, Parser};
use crate::{
    ppl::{
        command::Patterns,
        illegal,
        table::patterns::brain::{SHARE, WORDS},
    },
    sql::{SqlError, lexer::Token, limits},
};

impl Parser {
    /// The command, whose name was read.
    pub(super) fn patterns(&mut self) -> Result<Command, SqlError> {
        let field = self.expression()?;
        let by = if self.take_keyword("by") {
            self.list(Self::name)?
        } else {
            Vec::new()
        };
        let usual = limits::node().patterns;
        let mut read = Patterns {
            field,
            by,
            name: "patterns_field".to_owned(),
            is_brain: usual.is_brain,
            pattern: None,
            is_grouped: usual.is_grouped,
            is_numbered: usual.is_numbered,
            samples: usual.samples,
            at_once: usual.at_once,
            words: WORDS,
            share: SHARE,
        };
        while !self.is_done() {
            self.patterns_option(&mut read)?;
        }
        if !read.is_brain {
            // The patterns take the place of a field of their name before the rows are grouped.
            read.by.retain(|field| *field != read.name);
        }
        Ok(Command::Patterns(Box::new(read)))
    }

    fn patterns_option(&mut self, read: &mut Patterns) -> Result<(), SqlError> {
        // A negative count is none.
        let count = |parser: &mut Self| {
            let count = parser.whole()?;
            Ok::<_, SqlError>(usize::try_from(count).unwrap_or(0))
        };
        if self.option("method")? {
            read.is_brain = self.one_of(&["simple_pattern", "brain"])? == 1;
        } else if self.option("mode")? {
            read.is_grouped = self.one_of(&["label", "aggregation"])? == 1;
        } else if self.option("new_field")? {
            read.name = self.text()?;
        } else if self.option("pattern")? {
            read.pattern = Some(self.text()?).filter(|pattern| !pattern.is_empty());
        } else if self.option("show_numbered_token")? {
            read.is_numbered = self.flag()?;
        } else if self.option("max_sample_count")? {
            read.samples = count(self)?;
        } else if self.option("buffer_limit")? {
            // Without a limit, all lines are compared together.
            read.at_once = Some(count(self)?)
                .filter(|limit| *limit > 0)
                .unwrap_or(usize::MAX);
        } else if self.option("variable_count_threshold")? {
            read.words = count(self)?;
        } else if self.option("frequency_threshold_percentage")? {
            let Some((Token::Number(text), _)) = self.tokens.get(self.at) else {
                return Err(self.unexpected());
            };
            let share = text
                .parse()
                .ok()
                .filter(|share| (0.0..=1.0).contains(share));
            read.share =
                share.ok_or_else(|| illegal("Threshold percentage must be between 0.0 and 1.0"))?;
            self.at += 1;
        } else {
            return Err(self.unexpected());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

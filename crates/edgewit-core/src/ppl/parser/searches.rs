//! The commands that read more than one search (ADR 0409): `append`, `appendcol`, `appendpipe`, `join`, `lookup`,
//! `multisearch` and `union`, with the searches in brackets that they take.

use super::{Command, Parser, Query};
use crate::{
    ppl::{
        command::{Join, Kept, Lookup, On},
        illegal,
    },
    sql::{
        SqlError,
        expression::{self, Expr},
        lexer::Token,
        limits,
    },
};

/// How deep searches in brackets may be in each other.
const DEEPEST: usize = 20;

/// The words that may stand before `join`.
const BEFORE_JOIN: &[&str] = &[
    "inner", "left", "right", "full", "outer", "cross", "semi", "anti", "join",
];

/// A query that parses and that no search can answer.
pub(super) fn invalid(kind: &str, message: impl Into<String>) -> SqlError {
    SqlError {
        reason: "Invalid Query".to_owned(),
        ..crate::ppl::refused(kind, message)
    }
}

/// What a join of the kind `words` keeps, `None` for words that are no kind.
fn kept(words: &[String]) -> Option<Result<Kept, SqlError>> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let (costly, kept) = match words.as_slice() {
        [] | ["inner"] => return Some(Ok(Kept::Pairs)),
        ["left" | "outer"] | ["left", "outer"] => return Some(Ok(Kept::Left)),
        ["semi"] | ["left", "semi"] => return Some(Ok(Kept::Matched)),
        ["anti"] | ["left", "anti"] => return Some(Ok(Kept::Unmatched)),
        ["right"] | ["right", "outer"] => ("RIGHT", Kept::Right),
        ["cross"] => ("CROSS", Kept::Pairs),
        ["full"] | ["full", "outer"] => ("FULL", Kept::Full),
        _ => return None,
    };
    if limits::node().allows_all_joins {
        return Some(Ok(kept));
    }
    Some(Err(invalid(
        "SemanticCheckException",
        format!(
            "Join type {costly} is performance sensitive. Set plugins.calcite.all_join_types.allowed to true to enable it."
        ),
    )))
}

/// The names of `condition` where it is nothing but names with `AND` between them.
fn bare(condition: &Expr) -> Option<Vec<String>> {
    match condition {
        Expr::Field(name) if !name.contains('.') => Some(vec![name.clone()]),
        Expr::Join(expression::Join::And, left, right) => {
            let mut names = bare(left)?;
            names.extend(bare(right)?);
            Some(names)
        }
        _ => None,
    }
}

impl Parser {
    /// The command `word`, whose name was read; `None` for one that is not here.
    pub(super) fn on_searches(&mut self, word: &str) -> Option<Result<Command, SqlError>> {
        Some(match word {
            "append" => self.append(),
            "appendcol" => self.append_columns(),
            "appendpipe" => self.append_pipe(),
            "lookup" => self.lookup(),
            "graphlookup" => self.graph(false),
            "union" => self.union(),
            _ if BEFORE_JOIN.contains(&word) => self.join(word),
            _ => return None,
        })
    }

    /// `multisearch [...] [...]` and `union a, [...]`, which a query may start with.
    pub(super) fn start(&mut self) -> Result<Option<Command>, SqlError> {
        if self.take_keyword("multisearch") {
            let mut searches = Vec::new();
            while !self.is_done() {
                searches.push(self.search()?);
            }
            if searches.len() < 2 {
                return Err(invalid(
                    "SyntaxCheckException",
                    format!(
                        "Multisearch command requires at least two subsearches. Provided: {}",
                        searches.len()
                    ),
                ));
            }
            return Ok(Some(Command::Multisearch(searches)));
        }
        if !self.take_keyword("union") {
            return Ok(None);
        }
        let union = self.union()?;
        match &union {
            Command::Union { searches, .. } if searches.len() < 2 => Err(illegal(
                "Union command requires at least two datasets. Provided: 1",
            )),
            _ => Ok(Some(union)),
        }
    }

    /// What `read` reads between brackets.
    fn bracketed<T>(
        &mut self,
        read: impl FnOnce(&mut Self) -> Result<T, SqlError>,
    ) -> Result<T, SqlError> {
        self.symbol("[")?;
        if self.depth == DEEPEST {
            return Err(illegal(format!(
                "A query may have searches in brackets up to {DEEPEST} levels deep"
            )));
        }
        self.depth += 1;
        let index = self.index.clone();
        let read = read(self)?;
        self.index = index;
        self.depth -= 1;
        self.symbol("]")?;
        Ok(read)
    }

    /// `[source=a | ...]`.
    pub(super) fn search(&mut self) -> Result<Query, SqlError> {
        self.bracketed(Self::query)
    }

    /// `[source=a | ...]` or an index.
    fn dataset(&mut self) -> Result<Query, SqlError> {
        if self.peek_symbol("[") {
            self.search()
        } else {
            Ok(Query::of_index(self.name()?))
        }
    }

    /// `[source=a | ...]`; one without a source has no rows.
    fn append(&mut self) -> Result<Command, SqlError> {
        let search = self.bracketed(|parser| {
            if parser.peek_symbol("]") {
                return Ok(None);
            }
            let start = parser.at;
            if parser.take_symbol("|") {
                if parser.starts() {
                    parser.at = start;
                } else {
                    parser.pipeline()?;
                    return Ok(None);
                }
            }
            parser.query().map(Some)
        })?;
        Ok(Command::Append(search.map(Box::new)))
    }

    /// `[override=true] [a | b]`: the commands run on the source of the query.
    fn append_columns(&mut self) -> Result<Command, SqlError> {
        let replaces = self.option("override")? && self.flag()?;
        let search = self.bracketed(|parser| {
            Ok(Query {
                commands: parser.pipeline()?,
                ..Query::of_index(parser.index.clone())
            })
        })?;
        Ok(Command::AppendColumns {
            replaces,
            search: Box::new(search),
        })
    }

    /// `[| a | b]`: the commands run on the rows.
    fn append_pipe(&mut self) -> Result<Command, SqlError> {
        self.bracketed(|parser| {
            parser.take_symbol("|");
            parser.pipeline()
        })
        .map(Command::AppendPipe)
    }

    /// `[maxout=3] a[,] [source=b | ...]`.
    fn union(&mut self) -> Result<Command, SqlError> {
        let most = if self.option("maxout")? {
            Some(self.count()?)
        } else {
            None
        };
        let mut searches = vec![self.dataset()?];
        while self.take_symbol(",") || !self.is_done() {
            searches.push(self.dataset()?);
        }
        Ok(Command::Union { searches, most })
    }

    /// `a k [as b][, c] [replace|append|output d [as e][, f]]`.
    fn lookup(&mut self) -> Result<Command, SqlError> {
        let index = self.name()?;
        let keys = self.list(Self::renamed)?;
        let fills = self.take_keyword("append");
        let outputs = if fills || self.take_keyword("replace") || self.take_keyword("output") {
            self.list(Self::renamed)?
        } else {
            Vec::new()
        };
        Ok(Command::Lookup(Box::new(Lookup {
            search: Query::of_index(index),
            keys,
            outputs,
            fills,
        })))
    }

    /// `a [as b]`: the field, and its name beside the rows.
    fn renamed(&mut self) -> Result<(String, String), SqlError> {
        let name = self.name()?;
        let other = if self.take_keyword("as") {
            self.name()?
        } else {
            name.clone()
        };
        Ok((name, other))
    }

    /// `[left outer] join [type=left] [max=1] [overwrite=false] [left=l] [right=r] [on l.a = r.b | a, b] c [as r]`.
    fn join(&mut self, first: &str) -> Result<Command, SqlError> {
        let mut words = Vec::new();
        // Where the kind is, for the error of one that is none.
        let mut at = self.at;
        let mut word = first.to_owned();
        while word != "join" {
            words.push(word);
            word = self.name()?.to_ascii_lowercase();
            if !BEFORE_JOIN.contains(&word.as_str()) {
                self.at -= 1;
                return Err(self.unexpected());
            }
        }
        let (mut left, mut right) = (None, None);
        let (mut most, mut overwrites) = (None, true);
        loop {
            if self.option("type")? {
                if !words.is_empty() {
                    return Err(invalid(
                        "SemanticCheckException",
                        "Join type is ambiguous, remove either the join type before JOIN keyword or 'type=' option.",
                    ));
                }
                at = self.at;
                words.push(self.name()?.to_ascii_lowercase());
            } else if self.option("max")? {
                if matches!(self.tokens.get(self.at), Some((Token::Number(most), _)) if most.starts_with('-'))
                {
                    return Err(crate::ppl::refused(
                        "SemanticCheckException",
                        "max option must be a positive integer",
                    ));
                }
                most = Some(self.count()?).filter(|most| *most > 0);
            } else if self.option("overwrite")? {
                overwrites = self.flag()?;
            } else if self.option("left")? {
                left = Some(self.name()?);
            } else if self.option("right")? {
                right = Some(self.name()?);
            } else {
                break;
            }
            self.take_symbol(",");
        }
        let Some(kept) = kept(&words) else {
            self.at = at;
            return Err(self.unexpected());
        };
        let kept = kept?;
        let on = if self.take_keyword("on") || self.take_keyword("where") {
            let condition = self.expression()?;
            match bare(&condition) {
                Some(names) => On::Same(names),
                None => On::Condition(condition),
            }
        } else {
            On::Fields {
                names: self.keys()?,
                overwrites,
            }
        };
        let search = self.dataset()?;
        if self.take_keyword("as") {
            right = Some(self.name()?);
        }
        Ok(Command::Join(Box::new(Join {
            search,
            left,
            right,
            kept,
            most,
            on,
        })))
    }

    /// The names before the last one, which is of the index, or before a bracket.
    fn keys(&mut self) -> Result<Vec<String>, SqlError> {
        let mut names = Vec::new();
        while !self.peek_symbol("[") {
            let start = self.at;
            let name = self.name()?;
            let is_as = matches!(self.tokens.get(self.at), Some((Token::Name(word), _)) if word.eq_ignore_ascii_case("as"));
            if self.is_done() || is_as {
                self.at = start;
                break;
            }
            names.push(name);
            self.take_symbol(",");
        }
        Ok(names)
    }

    /// Whether a query that needs no source starts here.
    fn starts(&self) -> bool {
        matches!(self.tokens.get(self.at), Some((Token::Name(word), _))
            if ["multisearch", "union"].iter().any(|start| word.eq_ignore_ascii_case(start)))
    }
}

#[cfg(test)]
mod tests;

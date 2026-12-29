//! Reading a script: statements (`if`, `return`) over expressions, by recursive descent.

use std::collections::HashMap;

use super::{Expr, Lang, Op, Val};

/// The most operands, operators and parentheses one script may have, which bounds the recursion that reads and runs it.
const MOST: usize = 500;

/// How deep parentheses, calls, signs and blocks may nest, each counted once or twice.
const DEEPEST: usize = 80;

/// The `MovingFunctions` Edgewit has, with how many arguments each takes after `values`.
const MOVING: &[(&str, usize)] = &[
    ("max", 0),
    ("min", 0),
    ("sum", 0),
    ("unweightedAvg", 0),
    ("linearWeightedAvg", 0),
    ("stdDev", 1),
    ("ewma", 1),
];

/// The functions on numbers, with how many arguments each takes.
const MATH: &[(&str, usize)] = &[
    ("abs", 1),
    ("cbrt", 1),
    ("ceil", 1),
    ("exp", 1),
    ("floor", 1),
    ("log", 1),
    ("log10", 1),
    ("max", 2),
    ("min", 2),
    ("pow", 2),
    ("round", 1),
    ("signum", 1),
    ("sqrt", 1),
];

/// Those an `expression` calls by another name than `Math`, or does not have there.
const EXPRESSION: &[(&str, usize)] = &[("ln", 1)];

/// The operators on two operands, the loosest first; a longer one before the one it starts with.
const LEVELS: &[&[(&str, Op)]] = &[
    &[("||", Op::Or)],
    &[("&&", Op::And)],
    &[
        ("===", Op::Eq),
        ("!==", Op::Ne),
        ("==", Op::Eq),
        ("!=", Op::Ne),
    ],
    &[("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)],
    &[("+", Op::Add), ("-", Op::Sub)],
    &[("*", Op::Mul), ("/", Op::Div), ("%", Op::Rem)],
];

pub(super) struct Parser<'a> {
    pub(super) text: &'a str,
    lang: Lang,
    pub(super) parts: usize,
    pub(super) depth: usize,
    /// How many paths end without a `return`.
    pub(super) open: usize,
    /// How many loops the text is in.
    pub(super) loops: usize,
    /// The variables of a condition, each with how many parts it has; `None` in the scripts of aggregations, which have
    /// neither variables nor texts nor `ctx`.
    pub(super) variables: Option<HashMap<String, (Expr, usize)>>,
    /// What a condition or a script over a document looks at: `ctx` or `doc`.
    pub(super) root: &'static str,
}

impl<'a> Parser<'a> {
    pub fn new(text: &'a str, lang: Lang) -> Self {
        Self {
            text,
            lang,
            parts: 0,
            depth: 0,
            open: 0,
            loops: 0,
            variables: None,
            root: "ctx",
        }
    }

    /// The whole script.
    pub fn script(mut self) -> Option<Expr> {
        let expr = match self.lang {
            Lang::Painless => self.statements()?,
            Lang::Expression => self.choice()?,
        };
        self.skip();
        self.text.is_empty().then_some(expr)
    }

    /// `if (condition) …`, with what follows as its `else`, or `return expression;`. Without a `return` on some path the
    /// script gives `null`, as in Painless.
    pub(super) fn statements(&mut self) -> Option<Expr> {
        while self.variables.is_some() && self.declares() {
            self.declaration()?;
        }
        self.skip();
        if self.text.is_empty() || self.text.starts_with('}') {
            self.open += 1;
            return Some(Expr::Literal(Val::Null));
        }
        if self.variables.is_some() && self.root == "ctx" && self.word("for") {
            return self.each();
        }
        if self.word("if") {
            self.enter()?;
            let condition = self.parenthesized()?;
            let open = self.open;
            let then = self.block()?;
            let otherwise = if self.word("else") {
                self.block()?
            } else {
                self.skip();
                if self.open > open && !(self.text.is_empty() || self.text.starts_with('}')) {
                    // What follows would run after the `if` too.
                    return None;
                }
                self.statements()?
            };
            self.depth -= 1;
            return Some(Expr::Choice(
                Box::new(condition),
                Box::new(then),
                Box::new(otherwise),
            ));
        }
        self.word("return");
        let expr = self.choice()?;
        while self.eat(";") {}
        Some(expr)
    }

    /// The statements of an `if` or an `else`: `{ … }`, or one.
    fn block(&mut self) -> Option<Expr> {
        self.enter()?;
        let inner = if self.eat("{") {
            let inner = self.statements()?;
            self.eat("}").then_some(inner)?
        } else {
            self.statement()?
        };
        self.depth -= 1;
        Some(inner)
    }

    /// One statement without braces.
    fn statement(&mut self) -> Option<Expr> {
        self.skip();
        let is_return = self.text.starts_with("return");
        is_return.then(|| self.statements())?
    }

    pub(super) fn choice(&mut self) -> Option<Expr> {
        self.enter()?;
        let mut expr = self.level(0)?;
        if self.eat("?") {
            let then = self.choice()?;
            if !self.eat(":") {
                return None;
            }
            let otherwise = self.choice()?;
            expr = Expr::Choice(Box::new(expr), Box::new(then), Box::new(otherwise));
        }
        self.depth -= 1;
        Some(expr)
    }

    /// The operators of `LEVELS[at]` and tighter ones, from the left.
    fn level(&mut self, at: usize) -> Option<Expr> {
        let Some(ops) = LEVELS.get(at) else {
            return self.unary();
        };
        let mut left = self.level(at + 1)?;
        while let Some((_, op)) = ops.iter().find(|(text, _)| self.eat(text)) {
            self.count()?;
            left = Expr::Binary(*op, Box::new(left), Box::new(self.level(at + 1)?));
        }
        Some(left)
    }

    fn unary(&mut self) -> Option<Expr> {
        self.enter()?;
        let expr = if self.eat("-") {
            Expr::Neg(Box::new(self.unary()?))
        } else if self.eat("!") {
            Expr::Not(Box::new(self.unary()?))
        } else if self.eat("+") {
            self.unary()?
        } else {
            self.operand()?
        };
        self.depth -= 1;
        Some(expr)
    }

    fn operand(&mut self) -> Option<Expr> {
        self.count()?;
        self.skip();
        if self.text.starts_with('(') {
            return self.parenthesized();
        }
        if self.variables.is_some() && self.text.starts_with(['\'', '"']) {
            return Some(Expr::Literal(Val::Text(self.quoted()?.into())));
        }
        let end = self
            .text
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'))
            .unwrap_or(self.text.len());
        let (word, rest) = self.text.split_at(end);
        self.text = rest;
        match word {
            "true" => return Some(Expr::Literal(Val::Bool(true))),
            "false" => return Some(Expr::Literal(Val::Bool(false))),
            "null" => return Some(Expr::Literal(Val::Null)),
            "values" => return Some(Expr::Values),
            // The one `buckets_path` given as a string, which Timeline reads.
            "_value" => return Some(Expr::Param(word.to_owned())),
            "params" => return self.key(),
            "Double.isNaN" => return Some(Expr::Math("isNaN", self.args(1)?)),
            _ => {}
        }
        if let Some((expr, parts, rest)) = self.known(word) {
            return self.path(expr, parts, rest);
        }
        if let Some(name) = word.strip_prefix("params.") {
            return (!name.is_empty() && !name.contains('.')).then(|| Expr::Param(name.to_owned()));
        }
        if let Some(name) = word.strip_prefix("Math.") {
            return self.math(MATH, name);
        }
        if let Some(name) = word.strip_prefix("MovingFunctions.") {
            let &(_, extra) = MOVING.iter().find(|(known, _)| *known == name)?;
            let mut args = self.args(extra + 1)?;
            return (args.remove(0) == Expr::Values).then(|| Expr::Moving(name.to_owned(), args));
        }
        if word.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            return self.number(word);
        }
        if self.lang == Lang::Painless || word.is_empty() || word.contains('.') {
            return None;
        }
        if self.text.trim_start().starts_with('(') {
            return self
                .math(EXPRESSION, word)
                .or_else(|| self.math(MATH, word));
        }
        Some(Expr::Param(word.to_owned()))
    }

    fn math(&mut self, known: &'static [(&str, usize)], name: &str) -> Option<Expr> {
        let &(name, takes) = known.iter().find(|(known, _)| *known == name)?;
        Some(Expr::Math(name, self.args(takes)?))
    }

    /// `['name']` after `params`.
    fn key(&mut self) -> Option<Expr> {
        if !self.eat("[") {
            return None;
        }
        let name = self.quoted()?;
        self.eat("]").then_some(Expr::Param(name))
    }

    /// A text in quotes.
    pub(super) fn quoted(&mut self) -> Option<String> {
        let quote = ["'", "\""].into_iter().find(|quote| self.eat(quote))?;
        let (text, rest) = self.text.split_once(quote)?;
        self.text = rest;
        (!text.contains('\\')).then(|| text.to_owned())
    }

    fn parenthesized(&mut self) -> Option<Expr> {
        if !self.eat("(") {
            return None;
        }
        let inner = self.choice()?;
        self.eat(")").then_some(inner)
    }

    /// `(a, b)` with `count` arguments.
    fn args(&mut self, count: usize) -> Option<Vec<Expr>> {
        let mut args = Vec::new();
        for at in 0..count {
            if !self.eat(if at == 0 { "(" } else { "," }) {
                return None;
            }
            args.push(self.choice()?);
        }
        self.eat(")").then_some(args)
    }

    /// A number: an integer without a point or a `d` or `f` after it.
    fn number(&mut self, word: &str) -> Option<Expr> {
        let digits = word.trim_end_matches(['d', 'D', 'f', 'F']);
        if digits.len() == word.len()
            && self.lang == Lang::Painless
            && let Ok(whole) = word.trim_end_matches(['l', 'L']).parse::<i64>()
        {
            return Some(Expr::Literal(Val::Int(whole)));
        }
        let mut digits = digits.to_owned();
        // The sign of an exponent ends the word: `1e` and `-3`.
        if digits.ends_with(['e', 'E']) && self.text.starts_with(['+', '-']) {
            let end = self.text[1..]
                .find(|c: char| !c.is_ascii_digit())
                .map_or(self.text.len(), |at| at + 1);
            let (exponent, rest) = self.text.split_at(end);
            digits.push_str(exponent);
            self.text = rest;
        }
        let number: f64 = digits.parse().ok()?;
        number
            .is_finite()
            .then_some(Expr::Literal(Val::Num(number)))
    }

    fn count(&mut self) -> Option<()> {
        self.add(1)
    }

    pub(super) fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= DEEPEST).then_some(())
    }

    pub(super) fn add(&mut self, parts: usize) -> Option<()> {
        self.parts += parts;
        (self.parts <= MOST).then_some(())
    }

    pub(super) fn skip(&mut self) {
        self.text = self.text.trim_start();
    }

    /// Takes the operator `text`, if it comes next.
    pub(super) fn eat(&mut self, text: &str) -> bool {
        self.skip();
        let rest = self.text.strip_prefix(text);
        self.text = rest.unwrap_or(self.text);
        rest.is_some()
    }

    /// Takes the keyword `word`, if it comes next.
    pub(super) fn word(&mut self, word: &str) -> bool {
        self.skip();
        let is_part = |c: char| c.is_ascii_alphanumeric() || c == '_';
        match self.text.strip_prefix(word) {
            Some(rest) if !rest.starts_with(is_part) => {
                self.text = rest;
                true
            }
            _ => false,
        }
    }
}

//! Statements: what they declare, and which of them can be reached.

use super::{Checker, Want, cannot_cast, converted};
use crate::{
    ast::{Block, Expr, Kind, Statement, Step as Read},
    code::{Code, Constant, Do, Does, Step},
    fault::{Fault, compile},
    types::{Type, cast},
    value::Value,
};

/// Where a statement stands.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Around {
    /// It is the last one of its function, so its value is what the function gives.
    is_last: bool,
    is_in_loop: bool,
    is_last_in_loop: bool,
}

impl Around {
    /// The statements of a script or function.
    pub fn script() -> Self {
        Self {
            is_last: true,
            ..Self::default()
        }
    }

    fn in_loop() -> Self {
        Self {
            is_last: false,
            is_in_loop: true,
            is_last_in_loop: true,
        }
    }
}

/// How the statements end.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Ends {
    /// What every path does.
    every: u8,
    /// What some path does.
    some: u8,
}

/// Every path leaves the function.
const METHOD: u8 = 1;
/// Every path leaves the loop.
const LOOP: u8 = 2;
/// No path goes on to the next statement.
const ALL: u8 = 4;
/// Some path goes on with the loop, or leaves it.
const CONTINUE: u8 = 1;
const BREAK: u8 = 2;

impl Ends {
    fn left() -> Self {
        Self {
            every: METHOD | LOOP | ALL,
            some: 0,
        }
    }

    pub fn is_method(self) -> bool {
        self.every & METHOD != 0
    }

    /// The ends of two ways through a statement.
    fn or(self, other: Self) -> Self {
        Self {
            every: self.every & other.every,
            some: self.some | other.some,
        }
    }

    /// The ends of a loop with these statements.
    fn of_loop(self, is_endless: bool) -> Self {
        let is_left = is_endless && self.some & BREAK == 0;
        Self {
            every: if is_left { METHOD | ALL } else { 0 },
            some: 0,
        }
    }
}

type Steps = (Vec<Step>, Ends);

impl Checker<'_> {
    pub(super) fn block(&mut self, block: &Block, around: Around) -> Result<Steps, Fault> {
        let mut steps = Vec::new();
        let mut ends = Ends::default();
        if block.statements.is_empty() {
            return Err(compile(block.at, "invalid block: found no statements"));
        }
        let last = block.statements.len() - 1;
        for (at, statement) in block.statements.iter().enumerate() {
            let is_last = at == last;
            let around = Around {
                is_last: around.is_last && is_last,
                is_last_in_loop: around.is_last_in_loop && is_last,
                ..around
            };
            let found = self.statement(statement, around, &mut steps)?;
            if found.every & ALL != 0 && !is_last {
                let why = "invalid block: unreachable statement";
                return Err(compile(block.at, why));
            }
            ends = Ends {
                every: found.every,
                some: ends.some | found.some,
            };
        }
        Ok((steps, ends))
    }

    fn inner(&mut self, block: &Block, around: Around) -> Result<Steps, Fault> {
        self.inside(|checker| checker.block(block, around))
    }

    fn statement(
        &mut self,
        statement: &Statement,
        around: Around,
        steps: &mut Vec<Step>,
    ) -> Result<Ends, Fault> {
        let at = statement.at;
        let (does, ends) = match &statement.kind {
            Read::If { when, then, other } => {
                self.choice(at, when, then.as_ref(), other.as_ref(), around)?
            }
            Read::While(when, body) => self.while_loop(at, when, body.as_ref())?,
            Read::Do(body, when) => self.do_loop(at, when, body.as_ref())?,
            Read::For { .. } => self.inside(|checker| checker.for_loop(statement))?,
            Read::Each { .. } => self.each(statement)?,
            Read::Declare { class, names } => {
                self.declare(class, names, steps)?;
                return Ok(Ends::default());
            }
            Read::Continue | Read::Break => leave(statement, around)?,
            Read::Return(value) => (self.returned(at, value.as_ref())?, Ends::left()),
            Read::Try { body, catches } => self.tried(at, body.as_ref(), catches, around)?,
            Read::Throw(value) => {
                let (code, from) = self.value(value, Want::typed(&Type::class("Exception")))?;
                let to = Type::class("Exception");
                (
                    Do::Throw(converted(code, &from, &to, false, false)?),
                    Ends::left(),
                )
            }
            Read::Expression(value) => self.computed(value, around)?,
        };
        self.starts.push(at);
        steps.push(Step { at, does });
        Ok(ends)
    }

    /// An expression alone; the last one of a function is what the function gives.
    fn computed(&mut self, value: &Expr, around: Around) -> Result<(Do, Ends), Fault> {
        let gives = self.scope().gives.clone();
        let is_given = around.is_last && gives != Type::Void;
        let want = Want {
            is_read: is_given,
            ..Want::default()
        };
        let (code, from) = self.value(value, want)?;
        if !is_given || from == Type::Void {
            return Ok((Do::Compute(code), Ends::default()));
        }
        let code = converted(code, &from, &gives, false, true)?;
        Ok((Do::Return(Some(code)), Ends::left()))
    }

    fn returned(&mut self, at: usize, value: Option<&Expr>) -> Result<Do, Fault> {
        let gives = self.scope().gives.clone();
        let Some(value) = value else {
            if gives != Type::Void {
                let why = format!("cannot cast from [{}] to [void]", gives.name());
                return Err(cannot_cast(at, why));
            }
            return Ok(Do::Return(None));
        };
        Ok(Do::Return(Some(self.typed(value, &gives, true)?)))
    }

    fn condition(&mut self, when: &Expr) -> Result<Code, Fault> {
        self.typed(when, &Type::Bool, false)
    }

    fn choice(
        &mut self,
        at: usize,
        when: &Expr,
        then: Option<&Block>,
        other: Option<&Option<Block>>,
        around: Around,
    ) -> Result<(Do, Ends), Fault> {
        let code = self.condition(when)?;
        let (false, Some(then)) = (is_constant(when), then) else {
            return Err(compile(at, "extraneous if block"));
        };
        let (then, ends) = self.inner(then, around)?;
        let Some(other) = other else {
            let does = Do::If(code, then, Vec::new());
            return Ok((does, Ends { every: 0, ..ends }));
        };
        let other = other
            .as_ref()
            .ok_or_else(|| compile(at, "extraneous else block."))?;
        let (other, other_ends) = self.inner(other, around)?;
        Ok((Do::If(code, then, other), ends.or(other_ends)))
    }

    /// The statements of a loop, which must not always end after the first time.
    fn looped(&mut self, at: usize, body: &Block, name: &str) -> Result<Steps, Fault> {
        let (steps, ends) = self.block(body, Around::in_loop())?;
        if ends.every & LOOP != 0 && ends.some & CONTINUE == 0 {
            return Err(compile(at, format!("extraneous {name} loop")));
        }
        Ok((steps, ends))
    }

    /// The condition of a loop, and whether it always holds.
    fn repeated(&mut self, at: usize, when: &Expr, name: &str) -> Result<(Code, bool), Fault> {
        let code = self.condition(when)?;
        if matches!(when.kind, Kind::Bool(false)) {
            return Err(compile(at, format!("extraneous {name} loop")));
        }
        Ok((code, is_constant(when)))
    }

    fn while_loop(
        &mut self,
        at: usize,
        when: &Expr,
        body: Option<&Block>,
    ) -> Result<(Do, Ends), Fault> {
        self.inside(|checker| {
            let (when, is_endless) = checker.repeated(at, when, "while")?;
            checker.rest_of_loop(
                at,
                "while",
                (Vec::new(), Some(when), None),
                body,
                is_endless,
            )
        })
    }

    /// The statements of a `while` or `for` loop after its head.
    fn rest_of_loop(
        &mut self,
        at: usize,
        name: &str,
        (first, when, after): (Vec<Step>, Option<Code>, Option<Code>),
        body: Option<&Block>,
        is_endless: bool,
    ) -> Result<(Do, Ends), Fault> {
        let (steps, ends) = match body {
            Some(body) => self.looped(at, body, name)?,
            None if is_endless && when.is_some() => {
                let why = format!("no paths escape from {name} loop");
                return Err(compile(at, why));
            }
            None => (Vec::new(), Ends::default()),
        };
        let does = Do::Loop {
            first,
            when,
            after,
            steps,
            is_do: false,
        };
        Ok((does, ends.of_loop(is_endless && body.is_some())))
    }

    fn do_loop(
        &mut self,
        at: usize,
        when: &Expr,
        body: Option<&Block>,
    ) -> Result<(Do, Ends), Fault> {
        let name = "do-while";
        let body = body.ok_or_else(|| compile(at, "extraneous do-while loop"))?;
        self.inside(|checker| {
            let (steps, ends) = checker.looped(at, body, name)?;
            let (when, is_endless) = checker.repeated(at, when, name)?;
            let does = Do::Loop {
                first: Vec::new(),
                when: Some(when),
                after: None,
                steps,
                is_do: true,
            };
            Ok((does, ends.of_loop(is_endless)))
        })
    }

    fn for_loop(&mut self, statement: &Statement) -> Result<(Do, Ends), Fault> {
        let Read::For {
            first,
            when,
            after,
            body,
        } = &statement.kind
        else {
            return Err(compile(statement.at, "illegal tree structure"));
        };
        let at = statement.at;
        let mut start = Vec::new();
        if let Some(first) = first {
            self.statement(first, Around::default(), &mut start)?;
        }
        let when = when
            .as_ref()
            .map(|when| self.repeated(at, when, "for"))
            .transpose()?;
        let after = after
            .as_ref()
            .map(|after| self.value(after, Want::default()))
            .transpose()?;
        let is_endless = when.as_ref().is_none_or(|(_, is_endless)| *is_endless);
        let head = (
            start,
            when.map(|(when, _)| when),
            after.map(|(after, _)| after),
        );
        self.rest_of_loop(at, "for", head, body.as_ref(), is_endless)
    }

    fn each(&mut self, statement: &Statement) -> Result<(Do, Ends), Fault> {
        let at = statement.at;
        let Read::Each {
            class,
            name,
            of,
            body,
        } = &statement.kind
        else {
            return Err(compile(at, "illegal tree structure"));
        };
        let (of, from) = self.value(of, Want::read())?;
        let to = self.named(class).ok_or_else(|| {
            compile(
                at,
                format!("invalid foreach loop: type [{class}] not found"),
            )
        })?;
        self.inside(|checker| {
            let slot = checker.define(name, to.clone(), true, at)?;
            let body = body.as_ref();
            let body = body.ok_or_else(|| compile(at, "extraneous foreach loop"))?;
            let (steps, ends) = checker.looped(at, body, "foreach")?;
            let item = match &from {
                Type::Array(item) => (**item).clone(),
                Type::Def => Type::Def,
                _ if Type::class("Iterable").takes(&from) => Type::Def,
                _ => {
                    let class = from.name();
                    let why = format!("invalid foreach loop: cannot iterate over type [{class}].");
                    return Err(compile(at, why));
                }
            };
            let cast = cast(&item, &to, true, true).map_err(|why| cannot_cast(at, why))?;
            let does = Do::Each {
                slot,
                cast,
                of,
                steps,
            };
            Ok((does, ends.of_loop(false)))
        })
    }

    fn declare(
        &mut self,
        class: &str,
        names: &[(usize, String, Option<Expr>)],
        steps: &mut Vec<Step>,
    ) -> Result<(), Fault> {
        for (at, name, value) in names {
            let at = *at;
            if self.named(name).is_some() {
                let why = format!("invalid declaration: type [{name}] cannot be a name");
                return Err(compile(at, why));
            }
            let of = self.named(class).ok_or_else(|| {
                let why = format!("invalid declaration: cannot resolve type [{class}]");
                compile(at, why)
            })?;
            let value = match value {
                Some(value) => self.typed(value, &of, false)?,
                None => Code {
                    at,
                    does: Does::Constant(blank(&of)),
                },
            };
            let slot = self.define(name, of, false, at)?;
            let does = Do::Set(slot, value);
            self.starts.push(at);
            steps.push(Step { at, does });
        }
        Ok(())
    }

    fn tried(
        &mut self,
        at: usize,
        body: Option<&Block>,
        catches: &[(usize, String, String, Option<Block>)],
        around: Around,
    ) -> Result<(Do, Ends), Fault> {
        let body = body.ok_or_else(|| compile(at, "extraneous try statement"))?;
        let (steps, mut ends) = self.inner(body, around)?;
        let mut caught = Vec::new();
        for (at, class, name, body) in catches {
            self.starts.push(*at);
            let refuse = |why: String| compile(*at, format!("invalid catch declaration: {why}"));
            if self.named(name).is_some() {
                return Err(refuse(format!("type [{name}] cannot be a name")));
            }
            let of = self
                .named(class)
                .ok_or_else(|| refuse(format!("cannot resolve type [{class}]")))?;
            let (slot, (steps, other)) = self.inside(|checker| {
                let slot = checker.define(name, of.clone(), false, *at)?;
                if !Type::class("Exception").takes(&of) {
                    let class = of.name();
                    let why = format!("cannot cast from [{class}] to [java.lang.Exception]");
                    return Err(cannot_cast(*at, why));
                }
                let steps = body.as_ref().map(|body| checker.block(body, around));
                Ok((slot, steps.transpose()?.unwrap_or_default()))
            })?;
            ends = ends.or(other);
            caught.push((of, slot, steps));
        }
        let catches = caught;
        Ok((Do::Try { steps, catches }, ends))
    }
}

fn leave(statement: &Statement, around: Around) -> Result<(Do, Ends), Fault> {
    let is_continue = statement.kind == Read::Continue;
    let name = if is_continue { "continue" } else { "break" };
    if !around.is_in_loop {
        let why = format!("invalid {name} statement: not inside loop");
        return Err(compile(statement.at, why));
    }
    if is_continue && around.is_last_in_loop {
        return Err(compile(statement.at, "extraneous continue statement"));
    }
    let (every, some) = if is_continue {
        (ALL, CONTINUE)
    } else {
        (ALL | LOOP, BREAK)
    };
    let ends = Ends { every, some };
    let does = if is_continue { Do::Continue } else { Do::Break };
    Ok((does, ends))
}

fn is_constant(of: &Expr) -> bool {
    matches!(of.kind, Kind::Bool(_))
}

/// What a variable holds before anything is written to it.
fn blank(of: &Type) -> Constant {
    match crate::value::blank(of) {
        Value::Bool(of) => Constant::Bool(of),
        Value::Byte(of) => Constant::Byte(of),
        Value::Short(of) => Constant::Short(of),
        Value::Char(of) => Constant::Char(of),
        Value::Int(of) => Constant::Int(of),
        Value::Long(of) => Constant::Long(of),
        Value::Float(of) => Constant::Float(of),
        Value::Double(of) => Constant::Double(of),
        _ => Constant::Null,
    }
}

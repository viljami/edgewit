//! Finds the functions and the variables of an expression.

use crate::{
    Metres,
    functions::{self, Function},
    lexer::Kind,
    parser::{DEEPEST, Read, What},
    run::Code,
    unread::{Cause, Unread},
    variable,
};

pub struct Compiler<'a> {
    source: &'a str,
    metres: Metres,
    pub variables: Vec<String>,
}

impl<'a> Compiler<'a> {
    pub fn new(source: &'a str, metres: Metres) -> Self {
        Self {
            source,
            metres,
            variables: Vec::new(),
        }
    }

    pub fn code(&mut self, read: &Read<'_>) -> Result<Code, Unread> {
        let two = |of: &[Read<'_>; 2], this: &mut Self| {
            let [a, b] = of;
            Ok(Box::new([this.code(a)?, this.code(b)?]))
        };
        Ok(match &read.what {
            What::Deep => return Err(Unread::deep(self.source, DEEPEST, read.at)),
            What::Number(kind, text) => number(*kind, text)?,
            What::Name(name) => self.variable(name),
            What::Call(name, given) => self.call(name, given, read.at)?,
            What::Of(kind, inner) => {
                let inner = self.code(inner)?;
                match kind {
                    Kind::Not => Code::Not(Box::new(inner)),
                    Kind::Flip => Code::Flip(Box::new(inner)),
                    Kind::Minus => Code::Minus(Box::new(inner)),
                    _ => inner,
                }
            }
            What::Both(kind, of) => Code::Both(*kind, two(of, self)?),
            What::Choice(of) => {
                let [when, then, other] = &**of;
                Code::Choice(Box::new([
                    self.code(when)?,
                    self.code(then)?,
                    self.code(other)?,
                ]))
            }
        })
    }

    /// A function, or a member that is called without anything, such as `doc['a'].min()`.
    fn call(&mut self, name: &str, given: &[Read<'_>], at: usize) -> Result<Code, Unread> {
        let (source, count) = (self.source, given.len());
        let invalid = |why| Unread::new(format!("Invalid expression '{source}': {why}"), at);
        let Some(function) = functions::named(name) else {
            if given.is_empty() && name.contains('.') {
                return Ok(self.variable(&format!("{name}()")));
            }
            return Err(invalid(format!("Unrecognized function call ({name}).")));
        };
        let takes = function.takes();
        if count != takes {
            return Err(invalid(format!(
                "Expected ({takes}) arguments for function call ({name}), but found ({count})."
            )));
        }
        let given = given.iter().map(|read| self.code(read));
        let given: Vec<Code> = given.collect::<Result<_, _>>()?;
        Ok(match function {
            Function::One(call) => Code::One(call, given.into()),
            Function::Two(call) => Code::Two(call, given.into()),
            Function::Distance(times) => Code::Distance(self.metres, times, given.into()),
        })
    }

    fn variable(&mut self, name: &str) -> Code {
        let name = variable::normal(name);
        let known = self.variables.iter().position(|known| *known == name);
        Code::Variable(known.unwrap_or_else(|| {
            self.variables.push(name);
            self.variables.len() - 1
        }))
    }
}

fn number(kind: Kind, text: &str) -> Result<Code, Unread> {
    let (digits, radix) = match kind {
        Kind::Hex => (&text[2..], 16),
        Kind::Octal => (&text[1..], 8),
        // The lexer takes nothing that is no number here.
        _ => return Ok(Code::Double(text.parse().unwrap_or(f64::NAN))),
    };
    let whole = i64::from_str_radix(digits, radix);
    whole.map(Code::Whole).map_err(|_| Unread {
        why: format!("For input string: \"{digits}\" under radix {radix}"),
        at: 0,
        cause: Cause::Number,
    })
}

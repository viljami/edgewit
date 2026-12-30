//! Calls of functions: the script's own, lambdas and references to methods.

use super::{Flow, Run, convert::adapt, dynamic::illegal};
use crate::{
    code::{Body, Referred},
    fault::{Fault, null, plain},
    pattern::Pattern,
    types::Type,
    value::{Function, Object, Value, show},
};

impl Run<'_> {
    /// Runs `body` with its arguments and the values around it.
    pub(super) fn body(
        &mut self,
        body: &Body,
        given: Vec<Value>,
        around: &[Value],
    ) -> Result<Value, Fault> {
        let mut slots = given;
        slots.resize(body.slots.max(slots.len()), Value::Null);
        for (slot, value) in body.captures.iter().zip(around) {
            slots[*slot] = value.clone();
        }
        let mut rounds = 0;
        Ok(match self.steps(&body.steps, &mut slots, &mut rounds)? {
            Flow::Return(value) => value,
            _ => crate::value::blank(&body.gives),
        })
    }

    /// The function of the script at `own`.
    pub(super) fn own(&mut self, own: usize, given: Vec<Value>) -> Result<Value, Fault> {
        self.step()?;
        let script = self.script;
        let body = script.functions.get(own).ok_or_else(null)?;
        let place = self.place;
        let result = self.deeper(|run| run.body(body, given, &[]))?;
        self.place = place;
        Ok(result)
    }

    /// Calls `function`, which a method got as an argument.
    ///
    /// # Errors
    ///
    /// What it throws.
    pub(crate) fn call(&mut self, function: &Value, given: Vec<Value>) -> Result<Value, Fault> {
        self.step()?;
        let Value::Object(object) = function else {
            return Err(null());
        };
        let Object::Function(function) = &**object else {
            return Err(plain("ClassCastException"));
        };
        let place = self.place;
        let result = match function {
            Function::Lambda(body, around) => {
                if body.takes.len() != given.len() {
                    let why = "due to an incorrect number of arguments";
                    return Err(illegal(format!(
                        "function reference [this::lambda] not found {why}"
                    )));
                }
                let given = typed(given, &body.takes)?;
                self.deeper(|run| run.body(body, given, around))
            }
            Function::Referred(referred) => self.deeper(|run| run.referred(referred, given)),
            Function::Bound(of, name) => self.deeper(|run| run.dynamic(of, name, given)),
            Function::Order(order) => self.deeper(|run| run.ordered(order, &given)),
        }?;
        self.place = place;
        Ok(result)
    }

    fn referred(&mut self, referred: &Referred, given: Vec<Value>) -> Result<Value, Fault> {
        match referred {
            Referred::Static(method) => {
                let given = typed(given, &method.takes)?;
                self.does(method, &given)
            }
            Referred::Member(method) => {
                let mut takes = vec![Type::Def];
                takes.extend(method.takes.iter().cloned());
                let given = typed(given, &takes)?;
                if given.first().is_none_or(Value::is_null) {
                    return Err(null());
                }
                self.does(method, &given)
            }
            Referred::Own(own) => {
                let script = self.script;
                let body = script.functions.get(*own).ok_or_else(null)?;
                let given = typed(given, &body.takes)?;
                self.own(*own, given)
            }
            Referred::Array(item) => self.array(&Type::Array(Box::new(item.clone())), &given),
            Referred::Open(class, name) => self.open(class, name, given),
        }
    }

    /// `Class::name` with as many arguments as it is given.
    fn open(&mut self, class: &Type, name: &str, given: Vec<Value>) -> Result<Value, Fault> {
        let count = given.len();
        let known = match class {
            Type::Class(class) if name == "new" => class.maker(count),
            Type::Class(class) => class.of_class(name, count),
            _ => None,
        };
        if let Some(method) = known {
            return self.referred(&Referred::Static(method), given);
        }
        let member = match (class, count.checked_sub(1)) {
            (Type::Class(class), Some(count)) => class.member(name, count, self.script.library),
            _ => None,
        };
        let member = member.ok_or_else(|| {
            let class = class.name();
            illegal(format!(
                "function reference [{class}::{name}/{count}] not found"
            ))
        })?;
        self.referred(&Referred::Member(member), given)
    }
}

/// Whether `pattern` is in the text of `of`, or is all of it.
pub(super) fn matches(of: &Value, pattern: &Value, is_whole: bool) -> Result<bool, Fault> {
    if of.is_null() {
        return Err(null());
    }
    let pattern: &Pattern = match pattern {
        Value::Object(object) => match &**object {
            Object::Pattern(pattern) => pattern,
            _ => return Err(null()),
        },
        _ => return Err(null()),
    };
    Ok(pattern.find(&show(of), 0, is_whole)?.is_some())
}

/// The arguments of a call as the types that it takes.
fn typed(given: Vec<Value>, takes: &[Type]) -> Result<Vec<Value>, Fault> {
    let arguments = given.into_iter().zip(takes);
    arguments
        .map(|(value, to)| adapt(value, to, false))
        .collect()
}

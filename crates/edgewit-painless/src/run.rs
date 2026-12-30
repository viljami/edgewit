//! Runs a checked script, and stops it when it goes on for too long or takes too much memory.

use crate::{
    check::Checked,
    classes::Done,
    code::{Code, Do, Does, Step},
    fault::{Fault, null, plain, thrown},
    map::{Kept, Map},
    types::Type,
    value::{Iterator, MapKind, Object, Value, walk},
};

pub(crate) mod access;
mod calculate;
mod call;
mod convert;
pub(crate) mod dynamic;
mod help;
mod random;

pub(crate) use access::count;
pub(crate) use calculate::known;
pub use convert::is_a;

/// How often the loops of one function may go round, as in OpenSearch.
const ROUNDS: usize = 1_000_000;
/// How deep calls and expressions may lie in each other.
const DEEPEST: usize = 500;
/// After how many steps a script looks whether it should stop.
const PAUSE: usize = 100;

/// What a script may take, and who watches it.
pub struct Limits<'a> {
    /// How many bytes its texts, lists and maps may take over its whole run.
    pub bytes: usize,
    /// Says that the script has to stop, such as when its request is cancelled.
    pub stop: &'a dyn Fn() -> Result<(), Fault>,
    /// Does what the methods of one context do, by their names.
    pub help: fn(&str, &[Value]) -> Done,
}

/// A script that runs.
pub struct Run<'a> {
    script: &'a Checked,
    limits: &'a Limits<'a>,
    /// Where in the script it is, for messages.
    pub(crate) place: usize,
    depth: usize,
    bytes: usize,
    steps: usize,
    /// Whether the last value that came from something of an unknown type is one that Java does not box.
    is_plain: bool,
    /// What the next random number is made of.
    seed: u64,
}

/// How a statement ends.
enum Flow {
    Next,
    Break,
    Continue,
    Return(Value),
}

type Slots = Vec<Value>;

/// Runs `script` with the values of its variables.
///
/// # Errors
///
/// What it throws, or the limit that it reaches.
pub fn run(script: &Checked, given: Vec<Value>, limits: &Limits<'_>) -> Result<Value, Fault> {
    let mut run = Run {
        script,
        limits,
        place: 0,
        depth: 0,
        bytes: 0,
        steps: 0,
        is_plain: false,
        seed: random::seed(),
    };
    walk::start();
    let result = run.body(&script.body, given, &[]);
    result.map_err(|fault| fault.or_at(run.place))
}

impl Run<'_> {
    /// Counts `bytes` that are written somewhere.
    ///
    /// # Errors
    ///
    /// More of them than a script may take.
    pub fn grow(&mut self, bytes: usize) -> Result<(), Fault> {
        self.fits(bytes)?;
        self.bytes += bytes;
        Ok(())
    }

    /// Whether the script may take `bytes` more, which are not counted yet.
    pub(crate) fn fits(&self, bytes: usize) -> Result<(), Fault> {
        if self.bytes.saturating_add(bytes) > self.limits.bytes {
            let limit = self.limits.bytes;
            let why =
                format!("[script] Data too large, the script takes more than [{limit}] bytes");
            return Err(thrown("CircuitBreakingException", why));
        }
        Ok(())
    }

    /// Counts a step, and looks now and then whether the script has to stop.
    ///
    /// # Errors
    ///
    /// Whatever stops it.
    pub fn step(&mut self) -> Result<(), Fault> {
        self.steps += 1;
        if self.steps.is_multiple_of(PAUSE) {
            (self.limits.stop)()?;
        }
        Ok(())
    }

    /// Runs `with` one level deeper.
    fn deeper<T>(&mut self, with: impl FnOnce(&mut Self) -> Result<T, Fault>) -> Result<T, Fault> {
        if self.depth >= DEEPEST {
            return Err(plain("StackOverflowError"));
        }
        self.depth += 1;
        let result = with(self);
        self.depth -= 1;
        walk::ended()?;
        result
    }

    fn steps(
        &mut self,
        steps: &[Step],
        slots: &mut Slots,
        rounds: &mut usize,
    ) -> Result<Flow, Fault> {
        for step in steps {
            match self.do_step(step, slots, rounds)? {
                Flow::Next => {}
                flow => return Ok(flow),
            }
        }
        Ok(Flow::Next)
    }

    fn do_step(
        &mut self,
        step: &Step,
        slots: &mut Slots,
        rounds: &mut usize,
    ) -> Result<Flow, Fault> {
        match &step.does {
            Do::Set(slot, value) => slots[*slot] = self.eval(value, slots)?,
            Do::Compute(value) => {
                self.eval(value, slots)?;
            }
            Do::Return(value) => {
                let value = value.as_ref().map(|value| self.eval(value, slots));
                return Ok(Flow::Return(value.transpose()?.unwrap_or(Value::Null)));
            }
            Do::If(when, then, other) => {
                let steps = if self.holds(when, slots)? {
                    then
                } else {
                    other
                };
                return self.deeper(|run| run.steps(steps, slots, rounds));
            }
            Do::Loop { .. } => return self.deeper(|run| run.repeat(step, slots, rounds)),
            Do::Each { .. } => return self.deeper(|run| run.each(step, slots, rounds)),
            Do::Continue => return Ok(Flow::Continue),
            Do::Break => return Ok(Flow::Break),
            Do::Throw(value) => return Err(self.thrown(value, slots)?),
            Do::Try { steps, catches } => {
                let result = self.deeper(|run| run.steps(steps, slots, rounds));
                return match result {
                    Ok(flow) => Ok(flow),
                    Err(fault) => {
                        let fault = fault.or_at(self.place);
                        self.catch(fault, catches, slots, rounds)
                    }
                };
            }
        }
        Ok(Flow::Next)
    }

    fn holds(&mut self, when: &Code, slots: &mut Slots) -> Result<bool, Fault> {
        match self.eval(when, slots)? {
            Value::Bool(holds) => Ok(holds),
            _ => Err(null()),
        }
    }

    /// Counts a round of a loop.
    fn round(&mut self, rounds: &mut usize, at: usize) -> Result<(), Fault> {
        self.step()?;
        *rounds += 1;
        if *rounds < ROUNDS {
            return Ok(());
        }
        self.place = at;
        let why =
            "The maximum number of statements that can be executed in a loop has been reached.";
        Err(thrown("PainlessError", why))
    }

    fn repeat(
        &mut self,
        step: &Step,
        slots: &mut Slots,
        rounds: &mut usize,
    ) -> Result<Flow, Fault> {
        let Do::Loop {
            first,
            when,
            after,
            steps,
            is_do,
        } = &step.does
        else {
            return Ok(Flow::Next);
        };
        self.steps(first, slots, rounds)?;
        let mut is_first = *is_do;
        loop {
            if let Some(when) = when
                && !std::mem::take(&mut is_first)
                && !self.holds(when, slots)?
            {
                return Ok(Flow::Next);
            }
            self.round(rounds, step.at)?;
            match self.steps(steps, slots, rounds)? {
                Flow::Break => return Ok(Flow::Next),
                Flow::Next | Flow::Continue => {}
                flow @ Flow::Return(_) => return Ok(flow),
            }
            if let Some(after) = after {
                self.eval(after, slots)?;
            }
        }
    }

    fn each(&mut self, step: &Step, slots: &mut Slots, rounds: &mut usize) -> Result<Flow, Fault> {
        let Do::Each {
            slot,
            cast,
            of,
            steps,
        } = &step.does
        else {
            return Ok(Flow::Next);
        };
        let of = self.eval(of, slots)?;
        let items = Self::iterator(&of)?;
        let place = self.place;
        while items.has_next() {
            self.round(rounds, step.at)?;
            self.place = place;
            let mut item = items.following()?;
            if let Some(cast) = cast {
                item = convert::convert(cast, item)?;
            }
            slots[*slot] = item;
            match self.steps(steps, slots, rounds)? {
                Flow::Break => return Ok(Flow::Next),
                Flow::Next | Flow::Continue => {}
                flow @ Flow::Return(_) => return Ok(flow),
            }
        }
        Ok(Flow::Next)
    }

    fn iterator(of: &Value) -> Result<Iterator, Fault> {
        if of.is_null() {
            return Err(dynamic::nothing());
        }
        Iterator::over(of).ok_or_else(|| {
            let class = crate::value::class_of(of);
            thrown(
                "IllegalArgumentException",
                format!("Cannot iterate over [{class}]"),
            )
        })
    }

    fn thrown(&mut self, value: &Code, slots: &mut Slots) -> Result<Fault, Fault> {
        let value = self.eval(value, slots)?;
        let fault = Self::fault_of(&value).ok_or_else(null)?;
        Ok(fault.or_at(self.place))
    }

    /// The error that an exception stands for.
    pub(crate) fn fault_of(value: &Value) -> Option<Fault> {
        match value {
            Value::Object(object) => match &**object {
                Object::Exception(class, why, at) => Some(Fault {
                    at: Some(*at),
                    class,
                    why: why.clone(),
                }),
                _ => None,
            },
            _ => None,
        }
    }

    /// Goes on where `fault` is caught, if it is.
    fn catch(
        &mut self,
        fault: Fault,
        catches: &[(Type, usize, Vec<Step>)],
        slots: &mut Slots,
        rounds: &mut usize,
    ) -> Result<Flow, Fault> {
        let place = fault.at.unwrap_or(self.place);
        let caught = Value::object(Object::Exception(fault.class, fault.why.clone(), place));
        for (class, slot, steps) in catches {
            // Java's errors, such as a loop that goes on for too long, are no exceptions.
            if crate::classes::named(fault.class).is_some() && is_a(&caught, class) {
                slots[*slot] = caught;
                return self.deeper(|run| run.steps(steps, slots, rounds));
            }
        }
        Err(fault)
    }

    pub(crate) fn eval(&mut self, code: &Code, slots: &mut Slots) -> Result<Value, Fault> {
        match &code.does {
            Does::Constant(constant) => Ok(constant.value()),
            Does::Local(slot) => Ok(slots[*slot].clone()),
            Does::Placed(of) => self.eval(of, slots),
            _ => self.deeper(|run| run.compute(code, slots)),
        }
    }

    fn compute(&mut self, code: &Code, slots: &mut Slots) -> Result<Value, Fault> {
        match &code.does {
            Does::Cast(cast, of) => {
                let value = self.eval(of, slots)?;
                self.place = of.place();
                return convert::convert(cast, value);
            }
            Does::Adapted(to, of) => {
                let value = self.eval(of, slots)?;
                return convert::adapt(value, to, self.is_plain);
            }
            Does::Item(..) | Does::Member(..) | Does::Call(..) | Does::Dynamic(..) => {
                return self.read(code, slots);
            }
            Does::Safe(of, slot, rest) => {
                let value = self.eval(of, slots)?;
                if value.is_null() {
                    return Ok(value);
                }
                slots[*slot] = value;
                return self.eval(rest, slots);
            }
            Does::Assign(to, value) => return self.assign(to, value, code.at, slots),
            Does::Change(change) => return self.change(change, code.at, slots),
            _ => self.place = code.at,
        }
        self.make(&code.does, slots)
    }

    /// Computes what is marked as a place in the script before its parts are.
    fn make(&mut self, does: &Does, slots: &mut Slots) -> Result<Value, Fault> {
        Ok(match does {
            Does::Unary(op, of, value) => {
                let value = self.eval(value, slots)?;
                self.is_plain = true;
                calculate::unary(*op, of, &value)?
            }
            Does::Calculate(op, of, left, right) => {
                let left = self.eval(left, slots)?;
                let right = self.eval(right, slots)?;
                let result = self.calculate(*op, of, left, right)?;
                self.is_plain = result.num().is_some();
                result
            }
            Does::Join(parts) => {
                let parts = self.all(parts, slots)?;
                self.join(&parts)?
            }
            Does::Compare(op, of, left, right) => {
                let left = self.eval(left, slots)?;
                let right = self.eval(right, slots)?;
                Value::Bool(calculate::compare(*op, of, &left, &right)?)
            }
            Does::Matches(text, pattern, is_whole) => {
                let text = self.eval(text, slots)?;
                let pattern = self.eval(pattern, slots)?;
                Value::Bool(call::matches(&text, &pattern, *is_whole)?)
            }
            Does::Not(of) => Value::Bool(!self.holds(of, slots)?),
            Does::And(left, right) => {
                Value::Bool(self.holds(left, slots)? && self.holds(right, slots)?)
            }
            Does::Or(left, right) => {
                Value::Bool(self.holds(left, slots)? || self.holds(right, slots)?)
            }
            Does::Choice(when, then, other) => {
                let chosen = if self.holds(when, slots)? {
                    then
                } else {
                    other
                };
                self.eval(chosen, slots)?
            }
            Does::Elvis(left, right) => match self.eval(left, slots)? {
                Value::Null => self.eval(right, slots)?,
                value => value,
            },
            Does::InstanceOf(of, class) => {
                let value = self.eval(of, slots)?;
                Value::Bool(!value.is_null() && is_a(&value, class))
            }
            Does::Own(own, given) => {
                let given = self.all(given, slots)?;
                self.own(*own, given)?
            }
            Does::Lambda(body, captured) => {
                let around = captured.iter().map(|slot| slots[*slot].clone()).collect();
                Self::function(crate::value::Function::Lambda(body.clone(), around))
            }
            Does::Reference(referred) => {
                Self::function(crate::value::Function::Referred(referred.clone()))
            }
            Does::Bound(of, name) => {
                let of = self.eval(of, slots)?;
                if of.is_null() {
                    return Err(null());
                }
                Self::function(crate::value::Function::Bound(of, name.clone()))
            }
            Does::Pattern(pattern) => Value::object(Object::Pattern(pattern.clone())),
            _ => self.collection(does, slots)?,
        })
    }

    fn collection(&mut self, does: &Does, slots: &mut Slots) -> Result<Value, Fault> {
        Ok(match does {
            Does::List(items) => {
                let items = self.all(items, slots)?;
                self.grow(items.len() * size_of::<Value>())?;
                Value::list(items)
            }
            Does::Map(pairs) => {
                let mut map = Map::new(Kept::Hashed);
                for (key, value) in pairs {
                    let key = self.eval(key, slots)?;
                    let value = self.eval(value, slots)?;
                    self.put_in(&mut map, key, value)?;
                }
                Value::map(MapKind::Hash, map)
            }
            Does::Filled(of, items) => {
                let items = self.all(items, slots)?;
                self.grow(items.len() * size_of::<Value>())?;
                Value::array(of.clone(), items)
            }
            Does::Array(of, sizes) => {
                let sizes = self.all(sizes, slots)?;
                self.array(of, &sizes)?
            }
            _ => Value::Null,
        })
    }

    pub(crate) fn all(&mut self, codes: &[Code], slots: &mut Slots) -> Result<Vec<Value>, Fault> {
        codes.iter().map(|code| self.eval(code, slots)).collect()
    }

    fn function(of: crate::value::Function) -> Value {
        Value::object(Object::Function(of))
    }

    /// A new array of type `of` with these sizes, the outermost first.
    pub(crate) fn array(&mut self, of: &Type, sizes: &[Value]) -> Result<Value, Fault> {
        let (Type::Array(item), Some((size, inner))) = (of, sizes.split_first()) else {
            return Ok(Value::Null);
        };
        let size = size.as_int().ok_or_else(null)?;
        let count = usize::try_from(size)
            .map_err(|_| thrown("NegativeArraySizeException", size.to_string()))?;
        self.grow(count.saturating_mul(size_of::<Value>()))?;
        if inner.is_empty() {
            let blank = crate::value::blank(item);
            return Ok(Value::array((**item).clone(), vec![blank; count]));
        }
        let items: Result<Vec<Value>, Fault> =
            (0..count).map(|_| self.array(item, inner)).collect();
        Ok(Value::array((**item).clone(), items?))
    }
}

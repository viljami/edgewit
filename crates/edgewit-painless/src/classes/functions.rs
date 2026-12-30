//! Functional interfaces, and the orders that `Comparator` makes.

use std::cmp::Ordering;

use super::{
    Done, Listed, Native,
    given::{is, value},
    iterables::holds,
    math::whole,
};
use crate::{
    fault::{Fault, null},
    run::Run,
    value::{Function, Object, Order, Value, compare, equal},
};

pub(super) fn order(of: Order) -> Value {
    Value::object(Object::Function(Function::Order(of)))
}

/// Calls the function that a method is called on.
fn call(run: &mut Run<'_>, of: &[Value]) -> Done {
    run.call(&of[0], of[1..].to_vec())
}

/// A functional interface whose only method is `lambda`.
macro_rules! function {
    ($name:literal, $lambda:literal, $signature:literal $(, $is:literal)?) => {
        Listed {
            name: concat!("java.util.function.", $name),
            is: &["Object" $(, $is)?],
            lambda: Some($lambda),
            has: &[($signature, call)],
            ..Listed::PLAIN
        }
    };
    ($name:literal, $lambda:literal, $signature:literal, with $more:expr) => {
        Listed {
            name: concat!("java.util.function.", $name),
            lambda: Some($lambda),
            has: $more,
            ..Listed::PLAIN
        }
    };
}

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.Comparator",
        lambda: Some("compare"),
        has: COMPARATOR,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Runnable",
        ..Listed::PLAIN
    },
    function!("Function", "apply", "def apply(def)", with FUNCTION),
    Listed {
        name: "java.util.function.UnaryOperator",
        is: &["Function"],
        lambda: Some("apply"),
        has: &[
            ("def apply(def)", call),
            ("static UnaryOperator identity()", IDENTITY),
        ],
        ..Listed::PLAIN
    },
    function!("BiFunction", "apply", "def apply(def,def)"),
    Listed {
        name: "java.util.function.BinaryOperator",
        is: &["BiFunction"],
        lambda: Some("apply"),
        has: &[
            ("def apply(def,def)", call),
            ("static BinaryOperator maxBy(Comparator)", |_, of| {
                Ok(order(Order::Most(of[0].clone())))
            }),
            ("static BinaryOperator minBy(Comparator)", |_, of| {
                Ok(order(Order::Least(of[0].clone())))
            }),
        ],
        ..Listed::PLAIN
    },
    function!("Predicate", "test", "boolean test(def)", with PREDICATE),
    function!("BiPredicate", "test", "boolean test(def,def)"),
    function!("Supplier", "get", "def get()"),
    function!("Consumer", "accept", "void accept(def)"),
    function!("BiConsumer", "accept", "void accept(def,def)"),
    function!("BooleanSupplier", "getAsBoolean", "boolean getAsBoolean()"),
    function!(
        "DoubleBinaryOperator",
        "applyAsDouble",
        "double applyAsDouble(double,double)"
    ),
    function!("DoubleConsumer", "accept", "void accept(double)"),
    function!("DoubleFunction", "apply", "def apply(double)"),
    function!("DoublePredicate", "test", "boolean test(double)"),
    function!("DoubleSupplier", "getAsDouble", "double getAsDouble()"),
    function!(
        "DoubleToIntFunction",
        "applyAsInt",
        "int applyAsInt(double)"
    ),
    function!(
        "DoubleToLongFunction",
        "applyAsLong",
        "long applyAsLong(double)"
    ),
    function!(
        "DoubleUnaryOperator",
        "applyAsDouble",
        "double applyAsDouble(double)"
    ),
    function!("IntBinaryOperator", "applyAsInt", "int applyAsInt(int,int)"),
    function!("IntConsumer", "accept", "void accept(int)"),
    function!("IntFunction", "apply", "def apply(int)"),
    function!("IntPredicate", "test", "boolean test(int)"),
    function!("IntSupplier", "getAsInt", "int getAsInt()"),
    function!(
        "IntToDoubleFunction",
        "applyAsDouble",
        "double applyAsDouble(int)"
    ),
    function!("IntToLongFunction", "applyAsLong", "long applyAsLong(int)"),
    function!("IntUnaryOperator", "applyAsInt", "int applyAsInt(int)"),
    function!(
        "LongBinaryOperator",
        "applyAsLong",
        "long applyAsLong(long,long)"
    ),
    function!("LongConsumer", "accept", "void accept(long)"),
    function!("LongFunction", "apply", "def apply(long)"),
    function!("LongPredicate", "test", "boolean test(long)"),
    function!("LongSupplier", "getAsLong", "long getAsLong()"),
    function!(
        "LongToDoubleFunction",
        "applyAsDouble",
        "double applyAsDouble(long)"
    ),
    function!("LongToIntFunction", "applyAsInt", "int applyAsInt(long)"),
    function!("LongUnaryOperator", "applyAsLong", "long applyAsLong(long)"),
    function!("ObjDoubleConsumer", "accept", "void accept(def,double)"),
    function!("ObjIntConsumer", "accept", "void accept(def,int)"),
    function!("ObjLongConsumer", "accept", "void accept(def,long)"),
    function!(
        "ToDoubleBiFunction",
        "applyAsDouble",
        "double applyAsDouble(def,def)"
    ),
    function!(
        "ToDoubleFunction",
        "applyAsDouble",
        "double applyAsDouble(def)"
    ),
    function!("ToIntBiFunction", "applyAsInt", "int applyAsInt(def,def)"),
    function!("ToIntFunction", "applyAsInt", "int applyAsInt(def)"),
    function!(
        "ToLongBiFunction",
        "applyAsLong",
        "long applyAsLong(def,def)"
    ),
    function!("ToLongFunction", "applyAsLong", "long applyAsLong(def)"),
];

const IDENTITY: Native = |_, _| Ok(order(Order::Same));

const FUNCTION: &[(&str, Native)] = &[
    ("def apply(def)", call),
    ("Function andThen(Function)", |_, of| {
        Ok(order(Order::After(of[0].clone(), value(of, 1)?.clone())))
    }),
    ("Function compose(Function)", |_, of| {
        Ok(order(Order::After(value(of, 1)?.clone(), of[0].clone())))
    }),
    ("static Function identity()", IDENTITY),
];

const PREDICATE: &[(&str, Native)] = &[
    ("boolean test(def)", call),
    ("Predicate and(Predicate)", |_, of| {
        Ok(order(Order::And(of[0].clone(), value(of, 1)?.clone())))
    }),
    ("static Predicate isEqual(def)", |_, of| {
        Ok(order(Order::Equal(of[0].clone())))
    }),
    ("Predicate negate()", |_, of| {
        Ok(order(Order::Not(of[0].clone())))
    }),
    ("Predicate or(Predicate)", |_, of| {
        let not = |of: &Value| order(Order::Not(of.clone()));
        let both = order(Order::And(not(&of[0]), not(value(of, 1)?)));
        Ok(order(Order::Not(both)))
    }),
];

const COMPARATOR: &[(&str, Native)] = &[
    ("int compare(def,def)", call),
    ("static Comparator comparing(Function)", |_, of| {
        by(of, None)
    }),
    (
        "static Comparator comparing(Function,Comparator)",
        |_, of| by(of, of.get(1)),
    ),
    (
        "static Comparator comparingDouble(ToDoubleFunction)",
        |_, of| by(of, None),
    ),
    ("static Comparator comparingInt(ToIntFunction)", |_, of| {
        by(of, None)
    }),
    (
        "static Comparator comparingLong(ToLongFunction)",
        |_, of| by(of, None),
    ),
    ("static Comparator naturalOrder()", |_, _| {
        Ok(order(Order::Natural))
    }),
    ("static Comparator nullsFirst(Comparator)", |_, of| {
        Ok(order(Order::Nulls(true, some(&of[0]))))
    }),
    ("static Comparator nullsLast(Comparator)", |_, of| {
        Ok(order(Order::Nulls(false, some(&of[0]))))
    }),
    ("Comparator reversed()", |_, of| {
        Ok(order(Order::Reversed(of[0].clone())))
    }),
    ("static Comparator reverseOrder()", |_, _| {
        Ok(order(Order::Reversed(order(Order::Natural))))
    }),
    ("Comparator thenComparing(Comparator)", |_, of| {
        let then = value(of, 1)?;
        Ok(order(Order::Then(of[0].clone(), then.clone())))
    }),
    ("Comparator thenComparing(Function,Comparator)", |_, of| {
        then(of, of.get(2))
    }),
    (
        "Comparator thenComparingDouble(ToDoubleFunction)",
        |_, of| then(of, None),
    ),
    ("Comparator thenComparingInt(ToIntFunction)", |_, of| {
        then(of, None)
    }),
    ("Comparator thenComparingLong(ToLongFunction)", |_, of| {
        then(of, None)
    }),
];

fn some(of: &Value) -> Option<Value> {
    (!of.is_null()).then(|| of.clone())
}

fn by(of: &[Value], then: Option<&Value>) -> Done {
    Ok(order(Order::By(value(of, 0)?.clone(), then.cloned())))
}

fn then(of: &[Value], and: Option<&Value>) -> Done {
    let next = by(&of[1..], and)?;
    Ok(order(Order::Then(of[0].clone(), next)))
}

impl Run<'_> {
    /// Calls a function that Java makes of others.
    pub(crate) fn ordered(&mut self, order: &Order, given: &[Value]) -> Done {
        let first = given.first().ok_or_else(null)?;
        match order {
            Order::Same => return Ok(first.clone()),
            Order::After(one, two) => {
                let between = self.call(one, vec![first.clone()])?;
                return self.call(two, vec![between]);
            }
            Order::Not(of) => return Ok(is(!holds(self, of, given.to_vec())?)),
            Order::And(one, two) => {
                return Ok(is(
                    holds(self, one, given.to_vec())? && holds(self, two, given.to_vec())?
                ));
            }
            Order::Equal(of) => return Ok(is(equal(of, first))),
            _ => {}
        }
        let second = given.get(1).ok_or_else(null)?;
        Ok(match order {
            Order::Most(by) => {
                let is_first = self.order(Some(by), first, second)?.is_ge();
                if is_first {
                    first.clone()
                } else {
                    second.clone()
                }
            }
            Order::Least(by) => {
                let is_first = self.order(Some(by), first, second)?.is_le();
                if is_first {
                    first.clone()
                } else {
                    second.clone()
                }
            }
            _ => Value::Int(whole(self.compared(order, first, second)?)),
        })
    }

    fn compared(&mut self, by: &Order, one: &Value, two: &Value) -> Result<Ordering, Fault> {
        match by {
            Order::By(of, then) => {
                let one = self.call(of, vec![one.clone()])?;
                let two = self.call(of, vec![two.clone()])?;
                self.order(then.as_ref(), &one, &two)
            }
            Order::Reversed(of) => self.order(Some(of), two, one),
            Order::Then(first, then) => {
                let order = self.order(Some(first), one, two)?;
                if order.is_eq() {
                    self.order(Some(then), one, two)
                } else {
                    Ok(order)
                }
            }
            Order::Key(then) => {
                let (one, two) = (super::entries::pair(one)?.0, super::entries::pair(two)?.0);
                self.order(then.as_ref(), &one, &two)
            }
            Order::Held(then) => {
                let (one, two) = (super::entries::pair(one)?.1, super::entries::pair(two)?.1);
                self.order(then.as_ref(), &one, &two)
            }
            Order::Nulls(is_first, then) => match (one.is_null(), two.is_null()) {
                (false, false) => match then {
                    Some(then) => self.order(Some(then), one, two),
                    None => Ok(Ordering::Equal),
                },
                (one, two) if *is_first => Ok(two.cmp(&one)),
                (one, two) => Ok(one.cmp(&two)),
            },
            _ => compare(one, two),
        }
    }
}

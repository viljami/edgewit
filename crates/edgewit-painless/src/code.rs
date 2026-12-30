//! A script whose types are known, ready to run.

use std::sync::Arc;

use crate::{
    ast::Op,
    classes::{ClassId, Method},
    pattern::Pattern,
    types::{Cast, Type},
    value::Value,
};

/// Something to compute, and where it stands in the script.
#[derive(Debug, Clone)]
pub struct Code {
    pub at: usize,
    pub does: Does,
}

/// A value that stands in the script.
#[derive(Debug, Clone, PartialEq)]
pub enum Constant {
    Null,
    Bool(bool),
    Byte(i8),
    Short(i16),
    Char(u16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Text(Arc<str>),
    /// A constant of a class, such as `Integer.MAX_VALUE`.
    Of(ClassId, Arc<str>),
}

#[derive(Debug, Clone)]
pub enum Does {
    Constant(Constant),
    Pattern(Arc<Pattern>),
    Local(usize),
    /// `+`, `-` or `~`, done in a type.
    Unary(Op, Type, Box<Code>),
    /// A calculation done in a type: numbers, truths, or whatever the values are.
    Calculate(Op, Type, Box<Code>, Box<Code>),
    /// A text of several values, all of which are computed before any is written.
    Join(Vec<Code>),
    /// A comparison done in a type.
    Compare(Op, Type, Box<Code>, Box<Code>),
    /// `=~`, and `==~` for a pattern that has to match the whole text.
    Matches(Box<Code>, Box<Code>, bool),
    Not(Box<Code>),
    And(Box<Code>, Box<Code>),
    Or(Box<Code>, Box<Code>),
    Choice(Box<Code>, Box<Code>, Box<Code>),
    Elvis(Box<Code>, Box<Code>),
    Cast(Cast, Box<Code>),
    /// What errors tell of at a place of its own, such as the `1` of `-1`.
    Placed(Box<Code>),
    InstanceOf(Box<Code>, Type),
    List(Vec<Code>),
    Map(Vec<(Code, Code)>),
    /// `new int[2][3]`: the type of the whole, and its sizes.
    Array(Type, Vec<Code>),
    /// `new int[] {1, 2}`: the type of the items.
    Filled(Type, Vec<Code>),
    /// A method or constructor that is known, with the object that it is called on first.
    Call(&'static Method, Vec<Code>),
    /// A method of a value whose type is not known.
    Dynamic(Arc<str>, Box<Code>, Vec<Code>),
    /// A function of the script.
    Own(usize, Vec<Code>),
    /// A field of a value whose type is not known, or `length` of an array.
    Member(Arc<str>, Box<Code>),
    Item(Box<Code>, Box<Code>),
    /// `of?.…`: nothing if the first is nothing, else the second with the first in a slot.
    Safe(Box<Code>, usize, Box<Code>),
    Assign(Box<Target>, Box<Code>),
    Change(Box<Change>),
    /// A lambda with the slots of the values around it that it uses.
    Lambda(Arc<Body>, Vec<usize>),
    /// `String::length` and `ArrayList::new`.
    Reference(Referred),
    /// `list::add` of a value.
    Bound(Box<Code>, Arc<str>),
    /// What came of a value whose type was not known becomes one of this type.
    Adapted(Type, Box<Code>),
}

/// What `Class::name` stands for.
#[derive(Debug, Clone)]
pub enum Referred {
    /// A static method or a constructor.
    Static(&'static Method),
    /// A method of the first argument.
    Member(&'static Method),
    /// A function of the script.
    Own(usize),
    Array(Type),
    /// `Class::name` where the number of arguments is only known when it is called.
    Open(Type, Arc<str>),
}

/// Something that can be written to.
#[derive(Debug, Clone)]
pub enum Target {
    Local(usize),
    Member(Code, Arc<str>),
    Item(Code, Code),
}

/// `to += value`, `to++` and the like.
#[derive(Debug, Clone)]
pub struct Change {
    pub to: Target,
    pub op: Op,
    /// The type that the calculation is done in; a text for `+=` that joins.
    pub of: Type,
    pub value: Code,
    /// What makes the old value one of that type, and the new one what the target holds.
    pub up: Option<Cast>,
    pub down: Option<Cast>,
    /// Whether this is what the target was before.
    pub is_before: bool,
}

/// A function, a lambda or the script itself.
#[derive(Debug)]
pub struct Body {
    pub name: String,
    /// The types of its arguments, which fill the first slots.
    pub takes: Vec<Type>,
    pub gives: Type,
    /// The slots for the values around a lambda.
    pub captures: Vec<usize>,
    pub slots: usize,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone)]
pub struct Step {
    pub at: usize,
    pub does: Do,
}

#[derive(Debug, Clone)]
pub enum Do {
    If(Code, Vec<Step>, Vec<Step>),
    /// Every loop but the one over the items of something.
    Loop {
        first: Vec<Step>,
        when: Option<Code>,
        after: Option<Code>,
        steps: Vec<Step>,
        /// Whether the condition is only looked at after the steps.
        is_do: bool,
    },
    Each {
        slot: usize,
        cast: Option<Cast>,
        of: Code,
        steps: Vec<Step>,
    },
    Set(usize, Code),
    Continue,
    Break,
    Return(Option<Code>),
    Try {
        steps: Vec<Step>,
        /// The class that each takes, the slot for it, and what to do.
        catches: Vec<(Type, usize, Vec<Step>)>,
    },
    Throw(Code),
    Compute(Code),
}

impl Constant {
    /// What a script has for it.
    #[must_use]
    pub fn value(&self) -> Value {
        match self {
            Constant::Null => Value::Null,
            Constant::Bool(of) => Value::Bool(*of),
            Constant::Byte(of) => Value::Byte(*of),
            Constant::Short(of) => Value::Short(*of),
            Constant::Char(of) => Value::Char(*of),
            Constant::Int(of) => Value::Int(*of),
            Constant::Long(of) => Value::Long(*of),
            Constant::Float(of) => Value::Float(*of),
            Constant::Double(of) => Value::Double(*of),
            Constant::Text(of) => Value::Text(of.clone()),
            Constant::Of(class, name) => class.constant(name).map_or(Value::Null, |(_, of)| of),
        }
    }
}

impl Value {
    /// A number as a constant.
    pub(crate) fn constant(&self) -> Option<Constant> {
        Some(match self {
            Self::Int(of) => Constant::Int(*of),
            Self::Long(of) => Constant::Long(*of),
            Self::Float(of) => Constant::Float(*of),
            Self::Double(of) => Constant::Double(*of),
            _ => return None,
        })
    }
}

impl Code {
    /// The place that an error in the cast of its value tells of.
    #[must_use]
    pub fn place(&self) -> usize {
        match &self.does {
            Does::Cast(_, of) | Does::Placed(of) => of.place(),
            _ => self.at,
        }
    }
}

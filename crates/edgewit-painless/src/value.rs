//! What a script calculates with: Java's values, held by reference where Java does.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use num_bigint::BigInt;

use crate::{
    classes::ClassId,
    code::{Body, Referred},
    map::Map,
    pattern::{Matcher, Pattern},
    time::Time,
    types::{Num, Type},
};

mod equal;
mod field;
mod held;
mod items;
mod kept;
mod number;
mod order;
mod show;
pub(crate) mod walk;

pub use equal::{equal, hash, same};
pub use field::{FieldKind, Lookup};
pub(crate) use field::{fixed_values, only_looked_up};
pub use held::holds;
pub use items::{Iterator, Removed, entries, items, len};
pub use kept::{Weight, weight};
pub use order::{compare, doubles, wrong_class};
pub use show::{class_of, letter, show, show_double, show_float};

/// A value. Texts and objects are shared, not copied.
#[derive(Debug, Clone)]
pub enum Value {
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
    Object(Rc<Object>),
}

/// Everything that Java holds on its heap, apart from texts and boxed numbers.
#[derive(Debug)]
pub enum Object {
    List(ListKind, RefCell<Vec<Value>>),
    Map(MapKind, RefCell<Map>),
    /// A set is a map without values.
    Set(MapKind, RefCell<Map>),
    Array(Type, RefCell<Vec<Value>>),
    /// A key and a value, and the map that they come from.
    Entry(Value, RefCell<Value>, Option<Value>),
    /// The keys, values or entries of a map, which change with it.
    View(View, Value),
    Iterator(Iterator),
    Builder(RefCell<String>),
    Optional(&'static str, Option<Value>),
    Function(Function),
    /// An exception's class and its message, and where in the script it was made.
    Exception(&'static str, Option<String>, usize),
    /// The items of a stream of objects, `int`s, `long`s or `double`s.
    Stream(StreamKind, RefCell<Vec<Value>>),
    /// How a stream is collected.
    Collector(Collector),
    Pattern(Arc<Pattern>),
    /// A pattern in a text: where it looks next, what it found last, and what was written so far.
    Matcher(RefCell<Matcher>),
    /// The fields of a document.
    Lookup(Box<dyn Lookup>),
    /// What `params._fields` has of a field: the list of what is stored.
    Stored(Value),
    /// A count that OpenSearch hands to a script: a `Number` of no class that scripts know.
    Count(i64),
    /// An object of a class of `classes::facts`, with what its methods give.
    Facts(&'static str, Vec<Value>),
    /// The letters of a word, in a class that scripts do not know.
    Letters(Arc<str>),
    /// A latitude and a longitude.
    Point(f64, f64),
    /// Bytes that no text has to be made of.
    Bytes(Arc<[u8]>),
    /// A `BigInteger`.
    Big(BigInt),
    /// A value of `java.time`.
    Time(Time),
    /// `new Object()`, whose number tells it from the others.
    Plain(ClassId, Cell<i32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Array,
    Linked,
    Deque,
    Stack,
    /// Cannot be changed, as `Collections.unmodifiableList` gives it.
    Fixed,
    /// Part of a document that is only shown.
    Shown,
    /// The values of a field.
    Field(FieldKind),
    /// Cannot grow, as `Arrays.asList` gives it.
    Sized,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Keys,
    Values,
    Entries,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapKind {
    Hash,
    Linked,
    Tree,
    /// Cannot be changed.
    Fixed,
    /// A document, or part of one, that is only shown.
    Shown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamKind {
    Any,
    Int,
    Long,
    Double,
}

/// What `Collectors` gives.
#[derive(Debug)]
pub enum Collector {
    List,
    Set,
    /// Into the collection that a function makes.
    To(Value),
    /// What stands between the texts, before them and after them.
    Joining([Arc<str>; 3]),
    Counting,
    /// The keys, the values, what joins two values of a key, and what makes the map.
    Map(Value, Value, Option<Value>, Option<Value>),
    /// What to group by, how each group is collected, and what makes the map.
    Grouping(Value, Option<Value>, Option<Value>),
    Partitioning(Value, Option<Value>),
    Mapping(Value, Value),
    Then(Value, Value),
    Summing(StreamKind, Value),
    Averaging(Value),
    /// What it starts with, what is read of each item, and what joins two.
    Reducing(Option<Value>, Option<Value>, Value),
    /// The greatest or the least item.
    Extreme(Value, i32),
}

/// Something that can be called.
#[derive(Debug)]
pub enum Function {
    /// A lambda of the script, with the values around it that it uses.
    Lambda(Arc<Body>, Vec<Value>),
    /// `String::length`, `int[]::new` or a function of the script.
    Referred(Referred),
    /// `x::name` of a value.
    Bound(Value, Arc<str>),
    /// An ordering of values.
    Order(Order),
}

/// A function that Java's own methods make, most of them of other functions.
#[derive(Debug)]
pub enum Order {
    Natural,
    By(Value, Option<Value>),
    Reversed(Value),
    Then(Value, Value),
    /// Entries by their keys, or by their values.
    Key(Option<Value>),
    Held(Option<Value>),
    /// Nothing comes first, or last.
    Nulls(bool, Option<Value>),
    /// The greater or the smaller of two values.
    Most(Value),
    Least(Value),
    /// Gives what it gets.
    Same,
    /// Calls one function with the result of another.
    After(Value, Value),
    Not(Value),
    And(Value, Value),
    Equal(Value),
}

impl Value {
    #[must_use]
    pub fn object(of: Object) -> Self {
        Self::Object(Rc::new(of))
    }

    #[must_use]
    pub fn text(of: impl Into<Arc<str>>) -> Self {
        Self::Text(of.into())
    }

    #[must_use]
    pub fn list(items: Vec<Self>) -> Self {
        Self::object(Object::List(ListKind::Array, RefCell::new(items)))
    }

    #[must_use]
    pub fn map(kind: MapKind, map: Map) -> Self {
        Self::object(Object::Map(kind, RefCell::new(map)))
    }

    #[must_use]
    pub fn set(kind: MapKind, map: Map) -> Self {
        Self::object(Object::Set(kind, RefCell::new(map)))
    }

    #[must_use]
    pub fn array(of: Type, items: Vec<Self>) -> Self {
        Self::object(Object::Array(of, RefCell::new(items)))
    }

    #[must_use]
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// The type of the number, if it is one.
    #[must_use]
    pub fn num(&self) -> Option<Num> {
        Some(match self {
            Self::Byte(_) => Num::Byte,
            Self::Short(_) => Num::Short,
            Self::Char(_) => Num::Char,
            Self::Int(_) => Num::Int,
            Self::Long(_) => Num::Long,
            Self::Float(_) => Num::Float,
            Self::Double(_) => Num::Double,
            _ => return None,
        })
    }
}

/// A new value of `of` before anything is written to it: `0`, `false` or nothing.
#[must_use]
pub fn blank(of: &Type) -> Value {
    match of {
        Type::Bool => Value::Bool(false),
        Type::Num(num) => Value::Int(0).number_as(*num),
        _ => Value::Null,
    }
}

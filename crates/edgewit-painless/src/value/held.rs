//! What objects hold: to free them without going as deep as they are nested, and to find loops.

use std::{collections::HashSet, rc::Rc};

use super::{Collector, Function, Object, Order, Value, walk};

impl Drop for Object {
    /// Frees what it holds one by one: a list in a list in a list may be deeper than the stack.
    fn drop(&mut self) {
        let mut left = Vec::new();
        self.visit(&mut |value| left.push(std::mem::replace(value, Value::Null)));
        while let Some(value) = left.pop() {
            if let Value::Object(mut object) = value
                && let Some(object) = Rc::get_mut(&mut object)
            {
                object.visit(&mut |value| left.push(std::mem::replace(value, Value::Null)));
            }
        }
    }
}

impl Object {
    /// Shows `with` every object that this one holds.
    fn visit(&mut self, with: &mut dyn FnMut(&mut Value)) {
        let mut with = |value: &mut Value| {
            if matches!(value, Value::Object(_)) {
                with(value);
            }
        };
        match self {
            Self::List(_, items) | Self::Array(_, items) | Self::Stream(_, items) => {
                items.get_mut().iter_mut().for_each(with);
            }
            Self::Map(_, map) | Self::Set(_, map) => map.get_mut().visit(&mut with),
            Self::Entry(key, value, map) => {
                with(key);
                with(value.get_mut());
                map.iter_mut().for_each(with);
            }
            Self::View(_, of) | Self::Stored(of) => with(of),
            Self::Iterator(iterator) => iterator.visit(&mut with),
            Self::Optional(_, value) => value.iter_mut().for_each(with),
            Self::Function(function) => function.visit(&mut with),
            Self::Collector(collector) => collector.visit(&mut with),
            Self::Builder(_)
            | Self::Lookup(_)
            | Self::Point(..)
            | Self::Bytes(_)
            | Self::Big(_)
            | Self::Count(_)
            | Self::Facts(..)
            | Self::Letters(_)
            | Self::Exception(..)
            | Self::Pattern(_)
            | Self::Matcher(_)
            | Self::Time(_)
            | Self::Plain(..) => {}
        }
    }

    /// Copies of the objects that this one holds.
    fn held(&self) -> Vec<Value> {
        let mut held = self.all();
        held.retain(|value| matches!(value, Value::Object(_)));
        held
    }

    /// How many bytes of its own it holds, which are no values.
    pub(super) fn own(&self) -> usize {
        match self {
            Self::Builder(text) => text.borrow().capacity(),
            // Room for more items.
            Self::List(_, items) | Self::Array(_, items) | Self::Stream(_, items) => {
                let items = items.borrow();
                (items.capacity() - items.len()) * size_of::<Value>()
            }
            Self::Map(_, of) | Self::Set(_, of) => of.borrow().own(),
            Self::Bytes(bytes) => bytes.len(),
            Self::Letters(text) => text.len(),
            Self::Big(number) => usize::try_from(number.bits() / 8).unwrap_or(usize::MAX),
            Self::Exception(_, Some(why), _) => why.len(),
            _ => 0,
        }
    }

    /// How many bytes the places for its items take, of which it can get more.
    pub(super) fn places(&self) -> usize {
        match self {
            Self::Builder(text) => text.borrow().capacity(),
            Self::List(_, items) | Self::Array(_, items) | Self::Stream(_, items) => {
                items.borrow().capacity() * size_of::<Value>()
            }
            Self::Map(_, of) | Self::Set(_, of) => of.borrow().places(),
            _ => 0,
        }
    }

    /// Copies of the values that this one holds.
    pub(super) fn all(&self) -> Vec<Value> {
        let mut all = Vec::new();
        self.each(&mut |value| all.push(value.clone()));
        all
    }

    /// Shows `with` the values that this one holds.
    pub(super) fn each(&self, with: &mut dyn FnMut(&Value)) {
        match self {
            Self::List(_, items) | Self::Array(_, items) | Self::Stream(_, items) => {
                items.borrow().iter().for_each(with);
            }
            Self::Map(_, of) | Self::Set(_, of) => {
                let map = of.borrow();
                for entry in map.entries() {
                    with(&entry.key);
                    with(&entry.value);
                }
                map.by.iter().for_each(with);
            }
            Self::Entry(key, value, map) => {
                with(key);
                with(&value.borrow());
                map.iter().for_each(with);
            }
            Self::View(_, of) | Self::Stored(of) => with(of),
            Self::Iterator(iterator) => iterator.held().iter().for_each(with),
            Self::Optional(_, value) => value.iter().for_each(with),
            Self::Function(function) => function.held().iter().for_each(with),
            _ => {}
        }
    }
}

impl Function {
    fn visit(&mut self, with: &mut dyn FnMut(&mut Value)) {
        match self {
            Self::Lambda(_, around) => around.iter_mut().for_each(with),
            Self::Referred(_) => {}
            Self::Bound(of, _) => with(of),
            Self::Order(order) => order.visit(with),
        }
    }

    fn held(&self) -> Vec<Value> {
        match self {
            Self::Lambda(_, around) => around.clone(),
            Self::Referred(_) => Vec::new(),
            Self::Bound(of, _) => vec![of.clone()],
            Self::Order(order) => order.held(),
        }
    }
}

impl Order {
    fn visit(&mut self, with: &mut dyn FnMut(&mut Value)) {
        match self {
            Self::Natural | Self::Same => {}
            Self::By(one, two) => {
                with(one);
                two.iter_mut().for_each(with);
            }
            Self::Then(one, two) | Self::After(one, two) | Self::And(one, two) => {
                with(one);
                with(two);
            }
            Self::Key(of) | Self::Held(of) | Self::Nulls(_, of) => of.iter_mut().for_each(with),
            Self::Reversed(of)
            | Self::Most(of)
            | Self::Least(of)
            | Self::Not(of)
            | Self::Equal(of) => with(of),
        }
    }

    fn held(&self) -> Vec<Value> {
        match self {
            Self::Natural | Self::Same => Vec::new(),
            Self::By(one, two) => std::iter::once(one).chain(two).cloned().collect(),
            Self::Then(one, two) | Self::After(one, two) | Self::And(one, two) => {
                vec![one.clone(), two.clone()]
            }
            Self::Key(of) | Self::Held(of) | Self::Nulls(_, of) => of.iter().cloned().collect(),
            Self::Reversed(of)
            | Self::Most(of)
            | Self::Least(of)
            | Self::Not(of)
            | Self::Equal(of) => vec![of.clone()],
        }
    }
}

impl Collector {
    fn visit(&mut self, with: &mut dyn FnMut(&mut Value)) {
        match self {
            Self::List | Self::Set | Self::Joining(_) | Self::Counting => {}
            Self::Map(one, two, join, make) => {
                with(one);
                with(two);
                join.iter_mut().chain(make).for_each(with);
            }
            Self::Grouping(of, each, make) => {
                with(of);
                each.iter_mut().chain(make).for_each(with);
            }
            Self::Partitioning(of, each) => {
                with(of);
                each.iter_mut().for_each(with);
            }
            Self::Mapping(one, two) | Self::Then(one, two) => {
                with(one);
                with(two);
            }
            Self::Reducing(first, read, join) => {
                first.iter_mut().chain(read).for_each(&mut *with);
                with(join);
            }
            Self::To(of) | Self::Summing(_, of) | Self::Averaging(of) | Self::Extreme(of, _) => {
                with(of);
            }
        }
    }
}

/// Whether `value` is `of` or holds it, however deep.
#[must_use]
pub fn holds(value: &Value, of: &Value) -> bool {
    let (Value::Object(value), Value::Object(of)) = (value, of) else {
        return false;
    };
    let mut seen = HashSet::new();
    let mut left = vec![value.clone()];
    while let Some(next) = left.pop() {
        if Rc::ptr_eq(&next, of) {
            return true;
        }
        // What only one thing holds cannot be met twice.
        if Rc::strong_count(&next) > 2 && !seen.insert(Rc::as_ptr(&next)) {
            continue;
        }
        if !walk::seen(1) {
            return true;
        }
        let held = next.held().into_iter();
        left.extend(held.filter_map(|value| match value {
            Value::Object(object) => Some(object),
            _ => None,
        }));
    }
    false
}

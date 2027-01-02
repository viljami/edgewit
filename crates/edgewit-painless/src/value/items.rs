//! What a collection holds, and Java's iterators over it.

use std::cell::Cell;

use super::{ListKind, Object, Value, View};
use crate::fault::{Fault, null, plain};

/// An iterator. As in Java, it notices when its collection grows or shrinks under it.
#[derive(Debug)]
pub struct Iterator {
    /// The collection; its length is looked at before every step.
    of: Value,
    len: Cell<usize>,
    at: Cell<usize>,
    /// What it goes through, unless that is a list, which is read as it is by then.
    kept: Option<Vec<Value>>,
    /// Whether an item was given and not yet removed.
    can_remove: Cell<bool>,
}

/// Everything that a collection or an array holds, in its order; nothing if it is neither.
#[must_use]
pub fn items(of: &Value) -> Option<Vec<Value>> {
    let Value::Object(object) = of else {
        return None;
    };
    Some(match &**object {
        Object::List(_, items) | Object::Array(_, items) => items.borrow().clone(),
        Object::Set(_, map) => map.borrow().keys().cloned().collect(),
        Object::View(view, map) => {
            let entries = entries(map);
            match view {
                View::Entries => entries,
                View::Keys => entries.iter().filter_map(key).collect(),
                View::Values => entries.iter().filter_map(value).collect(),
            }
        }
        _ => return None,
    })
}

/// The entries of a map, through which it can be changed.
#[must_use]
pub fn entries(map: &Value) -> Vec<Value> {
    let Value::Object(object) = map else {
        return Vec::new();
    };
    let Object::Map(_, entries) = &**object else {
        return Vec::new();
    };
    let entry = |entry: &crate::map::Entry| {
        let (key, value) = (entry.key.clone(), entry.value.clone().into());
        Value::object(Object::Entry(key, value, Some(map.clone())))
    };
    entries.borrow().entries().map(entry).collect()
}

/// The key of an entry.
pub(super) fn key(entry: &Value) -> Option<Value> {
    match entry {
        Value::Object(object) => match &**object {
            Object::Entry(key, ..) => Some(key.clone()),
            _ => None,
        },
        _ => None,
    }
}

fn value(entry: &Value) -> Option<Value> {
    match entry {
        Value::Object(object) => match &**object {
            Object::Entry(_, value, _) => Some(value.borrow().clone()),
            _ => None,
        },
        _ => None,
    }
}

/// How many items a collection, a map or an array has.
#[must_use]
pub fn len(of: &Value) -> Option<usize> {
    let Value::Object(object) = of else {
        return None;
    };
    Some(match &**object {
        Object::List(_, items) | Object::Array(_, items) => items.borrow().len(),
        Object::Set(_, map) | Object::Map(_, map) => map.borrow().len(),
        Object::View(_, map) => return len(map),
        _ => return None,
    })
}

/// What an iterator's `remove` takes out of its collection.
#[derive(Debug)]
pub enum Removed {
    /// The item of a list at this place.
    At(usize),
    /// The key of a map or set.
    Key(Value),
}

impl Iterator {
    pub(super) fn visit(&mut self, with: &mut dyn FnMut(&mut Value)) {
        with(&mut self.of);
        self.kept.iter_mut().flatten().for_each(with);
    }

    pub(super) fn held(&self) -> Vec<Value> {
        let kept = self.kept.iter().flatten();
        std::iter::once(&self.of).chain(kept).cloned().collect()
    }

    /// An iterator over a collection or array; nothing for anything else.
    #[must_use]
    pub fn over(of: &Value) -> Option<Self> {
        let is_list = matches!(of, Value::Object(object)
            if matches!(&**object, Object::List(..) | Object::Array(..)));
        let kept = match of {
            _ if is_list => None,
            Value::Object(object) => match &**object {
                Object::View(_, map) => Some(entries(map)),
                _ => Some(items(of)?),
            },
            _ => return None,
        };
        Some(Self {
            of: of.clone(),
            len: len(of)?.into(),
            at: 0.into(),
            kept,
            can_remove: false.into(),
        })
    }

    #[must_use]
    pub fn collection(&self) -> &Value {
        &self.of
    }

    #[must_use]
    pub fn has_next(&self) -> bool {
        let len = match &self.kept {
            Some(kept) => kept.len(),
            // It counts what was there when it began.
            None if self.is_array_deque() => self.len.get(),
            None => len(&self.of).unwrap_or(0),
        };
        // Java's lists look for the end by its place, so a shorter list still seems to go on.
        if self.kept.is_none() && !self.is_array_deque() {
            return self.at.get() != len;
        }
        self.at.get() < len
    }

    fn is_array_deque(&self) -> bool {
        matches!(&self.of, Value::Object(object)
            if matches!(&**object, Object::List(ListKind::Deque, _)))
    }

    /// The next item.
    ///
    /// # Errors
    ///
    /// A collection that has changed, or that has no more.
    pub fn following(&self) -> Result<Value, Fault> {
        if len(&self.of) != Some(self.len.get()) {
            return Err(plain("ConcurrentModificationException"));
        }
        let at = self.at.get();
        let item = match (&self.kept, &self.of) {
            (Some(kept), _) => kept.get(at).cloned(),
            (None, Value::Object(object)) => match &**object {
                Object::List(_, items) | Object::Array(_, items) => items.borrow().get(at).cloned(),
                _ => None,
            },
            _ => None,
        };
        let item = item.ok_or_else(|| plain("NoSuchElementException"))?;
        self.at.set(at + 1);
        self.can_remove.set(true);
        let view = match &self.of {
            Value::Object(object) => match &**object {
                Object::View(view, _) => Some(*view),
                _ => None,
            },
            _ => None,
        };
        match view {
            Some(View::Keys) => key(&item).ok_or_else(null),
            Some(View::Values) => value(&item).ok_or_else(null),
            _ => Ok(item),
        }
    }

    /// What has to be taken out of the collection for `remove`, which may follow each item once.
    ///
    /// # Errors
    ///
    /// No item to remove.
    pub fn removed(&self) -> Result<Removed, Fault> {
        if !self.can_remove.replace(false) {
            return Err(plain("IllegalStateException"));
        }
        self.len.set(self.len.get().saturating_sub(1));
        let last = self.at.get().saturating_sub(1);
        let Some(kept) = &self.kept else {
            self.at.set(last);
            return Ok(Removed::At(last));
        };
        let item = kept.get(last).ok_or_else(null)?;
        Ok(Removed::Key(key(item).unwrap_or_else(|| item.clone())))
    }
}

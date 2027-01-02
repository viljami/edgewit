//! Methods, fields and items of values whose types are only known now.

use std::sync::Arc;

use super::{
    Run, Slots,
    convert::{adapt, runtime_class},
};
use crate::{
    check::getters,
    classes::Method,
    code::{Code, Does},
    fault::{Fault, thrown},
    types::{Num, Type},
    value::{ListKind, Object, Value, class_of},
};

/// Java's message for something that is called on nothing.
pub(super) fn nothing() -> Fault {
    nothing_on("callArgs[0]")
}

pub(super) fn nothing_on(name: &str) -> Fault {
    let why = format!("Cannot invoke \"Object.getClass()\" because \"{name}\" is null");
    thrown("NullPointerException", why)
}

pub(super) fn illegal(why: String) -> Fault {
    thrown("IllegalArgumentException", why)
}

impl Run<'_> {
    /// A field, an item or a method, whose object is computed before its place is marked.
    pub(super) fn read(&mut self, code: &Code, slots: &mut Slots) -> Result<Value, Fault> {
        match &code.does {
            Does::Member(name, of) => {
                let of = self.eval(of, slots)?;
                self.place = code.at;
                self.member(&of, name)
            }
            Does::Item(of, index) => {
                let of = self.eval(of, slots)?;
                let index = self.eval(index, slots)?;
                self.place = code.at;
                self.item(&of, &index)
            }
            Does::Dynamic(name, of, given) => {
                let of = self.eval(of, slots)?;
                self.place = code.at;
                let given = self.all(given, slots)?;
                self.dynamic(&of, name, given)
            }
            Does::Call(method, given) => {
                // The first is the object, if there is one: it is computed before the call begins.
                let is_member = given.len() > method.takes.len();
                let (of, rest) = given.split_at(usize::from(is_member));
                let mut values = self.all(of, slots)?;
                self.place = code.at;
                values.extend(self.all(rest, slots)?);
                if is_member && values[0].is_null() {
                    return Err(crate::fault::null());
                }
                self.does(method, &values)
            }
            _ => Ok(Value::Null),
        }
    }

    /// Calls `method`. A text that it makes counts as memory.
    pub(super) fn does(&mut self, method: &Method, given: &[Value]) -> Result<Value, Fault> {
        if let Some(Value::Object(object)) = given.first()
            && let Object::Lookup(lookup) = &**object
            && let Some(done) = lookup.own(method.name)
        {
            return done;
        }
        let result = (method.does)(self, given)?;
        if let Value::Text(text) = &result
            && Arc::strong_count(text) == 1
        {
            self.grow(text.len())?;
        }
        Ok(result)
    }

    /// `of.name(given)`.
    pub(crate) fn dynamic(
        &mut self,
        of: &Value,
        name: &str,
        given: Vec<Value>,
    ) -> Result<Value, Fault> {
        if of.is_null() {
            return Err(nothing());
        }
        let class = runtime_class(of);
        let method = class.and_then(|class| class.member(name, given.len(), self.script.library));
        let method = method.ok_or_else(|| {
            let (class, count) = (class_of(of), given.len());
            illegal(format!(
                "dynamic method [{class}, {name}/{count}] not found"
            ))
        })?;
        let mut values = vec![of.clone()];
        for (value, to) in given.into_iter().zip(&method.takes) {
            values.push(adapt(value, to, false)?);
        }
        let result = self.does(method, &values)?;
        self.is_plain = method.gives.is_primitive();
        Ok(result)
    }

    pub(super) fn member(&mut self, of: &Value, name: &str) -> Result<Value, Fault> {
        let Some(class) = runtime_class(of) else {
            return Err(nothing());
        };
        self.is_plain = false;
        let library = self.script.library;
        let mut getters = getters(name).into_iter();
        if let Some(getter) = getters.find_map(|getter| class.member(&getter, 0, library)) {
            self.is_plain = getter.gives.is_primitive();
            return self.does(getter, std::slice::from_ref(of));
        }
        if let Value::Object(object) = of {
            match &**object {
                Object::Array(_, items) if name == "length" => {
                    self.is_plain = true;
                    return Ok(super::access::count(items.borrow().len()));
                }
                Object::Map(..) | Object::Lookup(_) => {
                    return self.map_get(of, &Value::text(name));
                }
                Object::List(..) => {
                    let index: i32 = name
                        .parse()
                        .map_err(|_| illegal(format!("Illegal list shortcut value [{name}].")))?;
                    return self.item(of, &Value::Int(index));
                }
                _ => {}
            }
        }
        let class = class_of(of);
        Err(illegal(format!(
            "dynamic getter [{class}, {name}] not found"
        )))
    }

    /// `of[index]`, which counts from the end if it is less than 0.
    pub(super) fn item(&mut self, of: &Value, index: &Value) -> Result<Value, Fault> {
        self.is_plain = false;
        if let Value::Object(object) = of {
            match &**object {
                Object::Map(..) | Object::Lookup(_) => return self.map_get(of, index),
                Object::List(kind, items) => {
                    let items = items.borrow();
                    let at = place(index, items.len())?;
                    let item = usize::try_from(at).ok().and_then(|at| items.get(at));
                    return item.cloned().ok_or_else(|| outside(*kind, at, items.len()));
                }
                Object::Array(_, items) => {
                    let items = items.borrow();
                    let at = place(index, items.len())?;
                    let item = usize::try_from(at).ok().and_then(|at| items.get(at));
                    return item.cloned().ok_or_else(|| outside_array(at, items.len()));
                }
                _ => {}
            }
        }
        Err(not_a_list(of))
    }
}

pub(super) fn not_a_list(of: &Value) -> Fault {
    if of.is_null() {
        return nothing();
    }
    let class = class_of(of);
    illegal(format!(
        "Attempting to address a non-array-like type [{class}] as an array."
    ))
}

/// The place that `index` stands for among `len` items.
pub(super) fn place(index: &Value, len: usize) -> Result<i32, Fault> {
    let index = adapt(index.clone(), &Type::Num(Num::Int), false)?;
    let index = index.as_int().unwrap_or(0);
    if index < 0 {
        return Ok(index.saturating_add(i32::try_from(len).unwrap_or(i32::MAX)));
    }
    Ok(index)
}

/// What Java's lists throw for a place that they do not have.
pub(crate) fn outside(kind: ListKind, at: i32, len: usize) -> Fault {
    let (class, why) = match kind {
        ListKind::Linked => (
            "IndexOutOfBoundsException",
            format!("Index: {at}, Size: {len}"),
        ),
        ListKind::Stack if at >= 0 => (
            "ArrayIndexOutOfBoundsException",
            format!("Array index out of range: {at}"),
        ),
        ListKind::Stack => {
            // Java names how many items there is room for: that doubles from 10 on.
            let mut room = 10;
            while room < len {
                room *= 2;
            }
            return outside_array(at, room);
        }
        ListKind::Field(kind) => return kind.outside(at, len),
        ListKind::Sized => return outside_array(at, len),
        _ => (
            "IndexOutOfBoundsException",
            format!("Index {at} out of bounds for length {len}"),
        ),
    };
    thrown(class, why)
}

pub(super) fn outside_array(at: i32, len: usize) -> Fault {
    let why = format!("Index {at} out of bounds for length {len}");
    thrown("ArrayIndexOutOfBoundsException", why)
}

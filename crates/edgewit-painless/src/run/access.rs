//! Writes to variables, fields and items, and Java's maps under a script.

use std::cmp::Ordering;

use super::{
    Run, Slots,
    calculate::no_number,
    convert::{adapt, convert},
    dynamic::{illegal, not_a_list, nothing, outside, outside_array, place},
};
use crate::{
    ast::Op,
    code::{Change, Code, Target},
    fault::{Fault, HOLDS_ITSELF, null, plain, thrown},
    map::Map,
    types::{Num, Type},
    value::{ListKind, MapKind, Object, Value, class_of, compare, fixed_values, only_looked_up},
};

/// A number of items as Java counts them.
pub(crate) fn count(of: usize) -> Value {
    Value::Int(i32::try_from(of).unwrap_or(i32::MAX))
}

/// A target whose object and index are computed.
enum Place {
    Local(usize),
    Member(Value, String),
    Item(Value, Value),
}

/// Java refuses to change some collections.
pub(crate) fn fixed() -> Fault {
    plain("UnsupportedOperationException")
}

/// The refusal to change a document that a condition of an ingest pipeline is about.
pub(crate) fn shown() -> Fault {
    let why = "Mutating ingest documents in conditionals is not supported";
    thrown("UnsupportedOperationException", why)
}

/// Refuses a list whose items cannot be replaced.
pub(crate) fn replaceable(kind: ListKind) -> Result<(), Fault> {
    match kind {
        ListKind::Fixed => Err(fixed()),
        ListKind::Shown => Err(shown()),
        ListKind::Field(_) => Err(fixed_values()),
        _ => Ok(()),
    }
}

impl Run<'_> {
    fn target(&mut self, to: &Target, slots: &mut Slots) -> Result<Place, Fault> {
        Ok(match to {
            Target::Local(slot) => Place::Local(*slot),
            Target::Member(of, name) => Place::Member(self.eval(of, slots)?, name.to_string()),
            Target::Item(of, index) => {
                let of = self.eval(of, slots)?;
                Place::Item(of, self.eval(index, slots)?)
            }
        })
    }

    pub(super) fn assign(
        &mut self,
        to: &Target,
        value: &Code,
        at: usize,
        slots: &mut Slots,
    ) -> Result<Value, Fault> {
        let to = self.target(to, slots)?;
        let value = self.eval(value, slots)?;
        self.place = at;
        self.write(&to, value.clone(), slots)?;
        Ok(value)
    }

    /// `to += value` and the like: reads, calculates and writes.
    pub(super) fn change(
        &mut self,
        change: &Change,
        at: usize,
        slots: &mut Slots,
    ) -> Result<Value, Fault> {
        let to = self.target(&change.to, slots)?;
        self.place = at;
        let before = match &to {
            Place::Local(slot) => slots[*slot].clone(),
            Place::Member(of, name) => self.member(of, name)?,
            Place::Item(of, index) => self.item(of, index)?,
        };
        let left = match &change.up {
            Some(up) => convert(up, before.clone())?,
            None => before.clone(),
        };
        let right = self.eval(&change.value, slots)?;
        let shifts = matches!(change.op, Op::Left | Op::Right | Op::Unsigned);
        if let (Type::Def, Value::Bool(_), Some(num), false) =
            (&change.of, &left, right.num(), shifts)
        {
            let num = num.max(Num::Int).names().0;
            let why = format!("Cannot cast {num} to boolean");
            return Err(thrown("ClassCastException", why));
        }
        let mut after = if change.op == Op::Add && change.of.is_class("java.lang.String") {
            self.join(&[left, right])?
        } else {
            self.calculate(change.op, &change.of, left, right)?
        };
        if change.of == Type::Def && before.big().is_some() {
            // What the calculation makes of a `BigInteger` is none.
            let why = format!("Cannot cast {} to {}", class_of(&after), class_of(&before));
            return Err(thrown("ClassCastException", why));
        }
        if let Some(down) = &change.down {
            after = convert(down, after)?;
        } else if let (Type::Def, Some(num)) = (&change.of, before.num()) {
            // What held an `int` holds one afterwards, whatever was added.
            after = after.number_as(num);
        }
        self.write(&to, after.clone(), slots)?;
        Ok(if change.is_before { before } else { after })
    }

    fn write(&mut self, to: &Place, value: Value, slots: &mut Slots) -> Result<(), Fault> {
        let (of, index) = match to {
            Place::Local(slot) => {
                slots[*slot] = value;
                return Ok(());
            }
            Place::Member(of, name) => {
                if of.is_null() {
                    return Err(nothing());
                }
                let Value::Object(object) = of else {
                    return Err(no_setter(of, name));
                };
                let index = match &**object {
                    Object::Map(..) | Object::Lookup(_) => Value::text(name.as_str()),
                    Object::List(..) => {
                        let index = name.parse().map(Value::Int);
                        index.map_err(|_| {
                            illegal(format!("Illegal list shortcut value [{name}]."))
                        })?
                    }
                    _ => return Err(no_setter(of, name)),
                };
                (of, index)
            }
            Place::Item(of, index) => (of, index.clone()),
        };
        let Value::Object(object) = of else {
            return Err(not_a_list(of));
        };
        match &**object {
            Object::Map(..) | Object::Lookup(_) => self.map_put(of, index, value).map(|_| ()),
            Object::List(kind, items) => {
                let len = items.borrow().len();
                let at = place(&index, len)?;
                replaceable(*kind)?;
                refuse_loop(of, &value)?;
                match usize::try_from(at).ok().filter(|at| *at < len) {
                    Some(at) => items.borrow_mut()[at] = value,
                    None => return Err(outside(*kind, at, len)),
                }
                Ok(())
            }
            Object::Array(class, items) => {
                let len = items.borrow().len();
                let at = place(&index, len)?;
                let value = super::convert::adapt(value, class, false)?;
                refuse_loop(of, &value)?;
                match usize::try_from(at).ok().filter(|at| *at < len) {
                    Some(at) => items.borrow_mut()[at] = value,
                    None => return Err(outside_array(at, len)),
                }
                Ok(())
            }
            _ => Err(not_a_list(of)),
        }
    }

    /// Compares two keys of a map that is sorted by `by`.
    pub(crate) fn order(
        &mut self,
        by: Option<&Value>,
        one: &Value,
        two: &Value,
    ) -> Result<Ordering, Fault> {
        self.step()?;
        let Some(by) = by else {
            return compare(one, two);
        };
        let order = self.call(by, vec![one.clone(), two.clone()])?;
        if matches!(order, Value::Text(_) | Value::Object(_)) && order.num().is_none() {
            return Err(no_number(&order));
        }
        let order = adapt(order, &Type::INT, false)?;
        Ok(order.as_int().ok_or_else(null)?.cmp(&0))
    }

    /// Puts something in a map that no value holds yet.
    pub(crate) fn put_in(
        &mut self,
        map: &mut Map,
        key: Value,
        value: Value,
    ) -> Result<Option<Value>, Fault> {
        self.grow(4 * size_of::<Value>())?;
        let by = map.by.clone();
        map.put(key, value, &mut |one, two| {
            self.order(by.as_ref(), one, two)
        })
    }

    /// The value of `key`, or nothing.
    pub(crate) fn map_get(&mut self, of: &Value, key: &Value) -> Result<Value, Fault> {
        Ok(self.map_find(of, key)?.unwrap_or(Value::Null))
    }

    /// The value of `key` in a map or set, if it has the key.
    pub(crate) fn map_find(&mut self, of: &Value, key: &Value) -> Result<Option<Value>, Fault> {
        if let Value::Object(object) = of
            && let Object::Lookup(lookup) = &**object
        {
            return lookup.find(key).map(Some);
        }
        let map = map_of(of)?;
        let by = map.borrow().by.clone();
        let found = map
            .borrow()
            .get(key, &mut |one, two| self.order(by.as_ref(), one, two))?;
        if let Some(Value::Object(object)) = &found
            && let Object::Lookup(lookup) = &**object
            && let Some(whole) = lookup.whole()
        {
            return whole.map(Some);
        }
        Ok(found)
    }

    /// Keeps `value` under `key`, and gives what was there.
    pub(crate) fn map_put(
        &mut self,
        of: &Value,
        key: Value,
        value: Value,
    ) -> Result<Option<Value>, Fault> {
        if let Value::Object(object) = of
            && let Object::Lookup(lookup) = &**object
            && let Some(put) = lookup.put(&key, &value)
        {
            return put.map(Some);
        }
        let map = changing(of)?;
        refuse_loop(of, &key)?;
        refuse_loop(of, &value)?;
        self.grow(4 * size_of::<Value>())?;
        let by = map.borrow().by.clone();
        let mut taken = map.replace(Map::new(crate::map::Kept::Hashed));
        let result = taken.put(key, value, &mut |one, two| {
            self.order(by.as_ref(), one, two)
        });
        map.replace(taken);
        result
    }

    pub(crate) fn map_remove(&mut self, of: &Value, key: &Value) -> Result<Option<Value>, Fault> {
        let map = changing(of)?;
        let by = map.borrow().by.clone();
        let mut taken = map.replace(Map::new(crate::map::Kept::Hashed));
        let result = taken.remove(key, &mut |one, two| self.order(by.as_ref(), one, two));
        map.replace(taken);
        result
    }
}

fn no_setter(of: &Value, name: &str) -> Fault {
    let class = class_of(of);
    illegal(format!("dynamic setter [{class}, {name}] not found"))
}

/// The map of a map or a set.
pub(crate) fn map_of(of: &Value) -> Result<&std::cell::RefCell<Map>, Fault> {
    match of {
        Value::Object(object) => match &**object {
            Object::Map(_, map) | Object::Set(_, map) => Ok(map),
            Object::Lookup(_) => Err(only_looked_up()),
            _ => Err(null()),
        },
        _ => Err(null()),
    }
}

/// The map of a map or a set that is about to change.
pub(crate) fn changing(of: &Value) -> Result<&std::cell::RefCell<Map>, Fault> {
    if let Value::Object(object) = of
        && let Object::Map(kind, _) | Object::Set(kind, _) = &**object
    {
        match kind {
            MapKind::Fixed => return Err(fixed()),
            MapKind::Shown => return Err(shown()),
            _ => {}
        }
    }
    map_of(of)
}

/// Refuses to put into `of` something that holds `of`: it could never be freed, nor written as JSON.
pub(crate) fn refuse_loop(of: &Value, value: &Value) -> Result<(), Fault> {
    if crate::value::holds(value, of) {
        crate::value::walk::ended()?;
        return Err(illegal(HOLDS_ITSELF.to_owned()));
    }
    Ok(())
}

//! `Iterable`, `Collection` and their iterators, with what Painless adds to them.

use super::{
    Done, Listed, Native,
    given::{count, is, items, nothing, object, or_null, this, value},
    strings::joined,
};
use crate::{
    fault::{Fault, null, plain},
    map::{Kept, Map},
    run::{
        Run,
        access::{changing, fixed, refuse_loop, replaceable},
        is_a,
    },
    value::{Iterator, ListKind, MapKind, Object, Removed, Value, equal, len},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.lang.Iterable",
        has: ITERABLE,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Collection",
        is: &["Iterable"],
        has: COLLECTION,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Iterator",
        has: &[
            ("void forEachRemaining(Consumer)", |run, of| {
                while iterator(of)?.has_next() {
                    let next = iterator(of)?.following()?;
                    run.call(&of[1], vec![next])?;
                }
                Ok(nothing())
            }),
            ("boolean hasNext()", |_, of| {
                Ok(is(iterator(of)?.has_next()))
            }),
            ("def next()", |_, of| iterator(of)?.following()),
            ("void remove()", |run, of| {
                let removed = iterator(of)?.removed()?;
                let from = iterator(of)?.collection();
                match removed {
                    Removed::At(at) => {
                        list_of(from)?.borrow_mut().remove(at);
                    }
                    Removed::Key(key) => {
                        run.map_remove(&under(from), &key)?;
                    }
                }
                Ok(nothing())
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.PrimitiveIterator",
        is: &["Iterator"],
        ..Listed::PLAIN
    },
];

const ITERABLE: &[(&str, Native)] = &[
    ("void forEach(Consumer)", |run, of| {
        each(run, &of[0], |run, item| run.call(&of[1], vec![item]))?;
        Ok(nothing())
    }),
    ("Iterator iterator()", |_, of| over(&of[0])),
    ("boolean any(Predicate)", |run, of| {
        Ok(Value::Bool(first(run, of, true)?.is_some()))
    }),
    ("Collection asCollection()", |_, of| this(of)),
    ("List asList()", |_, of| {
        let is_list = matches!(super::given::object(of, 0), Ok(Object::List(..)));
        if is_list {
            this(of)
        } else {
            Ok(Value::list(items(of, 0)?))
        }
    }),
    ("def each(Consumer)", |run, of| {
        each(run, &of[0], |run, item| run.call(&of[1], vec![item]))?;
        this(of)
    }),
    ("def eachWithIndex(ObjIntConsumer)", |run, of| {
        let mut at = 0;
        each(run, &of[0], |run, item| {
            at += 1;
            run.call(&of[1], vec![item, Value::Int(at - 1)])
        })?;
        this(of)
    }),
    ("boolean every(Predicate)", |run, of| {
        Ok(Value::Bool(first(run, of, false)?.is_none()))
    }),
    ("List findResults(Function)", |run, of| {
        let mut found = collected(run, &of[0], &of[1])?;
        found.retain(|found| !found.is_null());
        Ok(Value::list(found))
    }),
    ("Map groupBy(Function)", |run, of| {
        let mut groups = Map::new(Kept::Linked);
        each(run, &of[0], |run, item| {
            let key = run.call(&of[1], vec![item.clone()])?;
            grouped(run, &mut groups, key, item)
        })?;
        Ok(Value::map(MapKind::Linked, groups))
    }),
    ("String join(String)", |run, of| {
        let between = super::given::text(of, 1)?;
        Ok(Value::text(joined(run, &items(of, 0)?, &between)?))
    }),
    ("double sum()", |_, of| {
        let mut sum = 0.0;
        for item in items(of, 0)? {
            sum += item.as_double().ok_or_else(null)?;
        }
        Ok(Value::Double(sum))
    }),
    ("double sum(ToDoubleFunction)", |run, of| {
        let mut sum = 0.0;
        each(run, &of[0], |run, item| {
            sum += run.call(&of[1], vec![item])?.as_double().ok_or_else(null)?;
            Ok(nothing())
        })?;
        Ok(Value::Double(sum))
    }),
];

const COLLECTION: &[(&str, Native)] = &[
    ("boolean add(def)", |run, of| {
        add(run, &of[0], of[1].clone())
    }),
    ("boolean addAll(Collection)", |run, of| {
        let mut changed = false;
        for item in items(of, 1)? {
            changed |= matches!(add(run, &of[0], item)?, Value::Bool(true));
        }
        Ok(is(changed))
    }),
    ("void clear()", |_, of| {
        match super::given::object(of, 0)? {
            Object::List(..) => shrinking_list(&of[0])?.borrow_mut().clear(),
            _ => changing(&under(&of[0]))?.borrow_mut().clear(),
        }
        Ok(nothing())
    }),
    ("boolean contains(def)", |run, of| {
        Ok(is(contains(run, &of[0], &of[1])?))
    }),
    ("boolean containsAll(Collection)", |run, of| {
        for item in items(of, 1)? {
            if !contains(run, &of[0], &item)? {
                return Ok(is(false));
            }
        }
        Ok(is(true))
    }),
    ("boolean isEmpty()", |_, of| {
        Ok(is(len(&of[0]).ok_or_else(null)? == 0))
    }),
    ("boolean removeAll(Collection)", |run, of| {
        value(of, 1)?;
        keep(run, &of[0], |run, item| Ok(!contains(run, &of[1], item)?))
    }),
    ("boolean removeIf(Predicate)", |run, of| {
        keep(run, &of[0], |run, item| {
            Ok(!holds(run, &of[1], vec![item.clone()])?)
        })
    }),
    ("boolean retainAll(Collection)", |run, of| {
        value(of, 1)?;
        keep(run, &of[0], |run, item| contains(run, &of[1], item))
    }),
    ("int size()", |_, of| {
        Ok(count(len(&of[0]).ok_or_else(null)?))
    }),
    ("Stream stream()", |run, of| {
        let items = items(of, 0)?;
        run.grow(items.len() * size_of::<Value>())?;
        Ok(super::streams::of(items))
    }),
    ("def[] toArray()", array),
    ("def[] toArray(Object[])", into_array),
    ("List collect(Function)", |run, of| {
        Ok(Value::list(collected(run, &of[0], &of[1])?))
    }),
    ("def collect(Collection,Function)", |run, of| {
        for item in collected(run, &of[0], &of[2])? {
            add(run, &of[1], item)?;
        }
        Ok(of[1].clone())
    }),
    ("def find(Predicate)", |run, of| {
        Ok(or_null(first(run, of, true)?))
    }),
    ("List findAll(Predicate)", |run, of| {
        let mut found = Vec::new();
        each(run, &of[0], |run, item| {
            if holds(run, &of[1], vec![item.clone()])? {
                found.push(item);
            }
            Ok(nothing())
        })?;
        Ok(Value::list(found))
    }),
    ("def findResult(Function)", |run, of| {
        result(run, &of[0], &of[1], &Value::Null)
    }),
    ("def findResult(def,Function)", |run, of| {
        result(run, &of[0], &of[2], &of[1])
    }),
    ("List split(Predicate)", |run, of| {
        let (mut yes, mut no) = (Vec::new(), Vec::new());
        each(run, &of[0], |run, item| {
            let to = if holds(run, &of[1], vec![item.clone()])? {
                &mut yes
            } else {
                &mut no
            };
            to.push(item);
            Ok(nothing())
        })?;
        Ok(Value::list(vec![Value::list(yes), Value::list(no)]))
    }),
];

/// Calls `with` for each item of `of`, which may not change meanwhile.
pub(super) fn each(
    run: &mut Run<'_>,
    of: &Value,
    mut with: impl FnMut(&mut Run<'_>, Value) -> Done,
) -> Result<(), Fault> {
    let items = Iterator::over(of).ok_or_else(null)?;
    while items.has_next() {
        run.step()?;
        with(run, items.following()?)?;
    }
    Ok(())
}

/// Whether `test` holds for its arguments.
pub(super) fn holds(run: &mut Run<'_>, test: &Value, given: Vec<Value>) -> Result<bool, Fault> {
    match run.call(test, given)? {
        Value::Bool(holds) => Ok(holds),
        _ => Err(null()),
    }
}

/// The first item for which the predicate gives `wanted`.
fn first(run: &mut Run<'_>, of: &[Value], wanted: bool) -> Result<Option<Value>, Fault> {
    let items = Iterator::over(&of[0]).ok_or_else(null)?;
    while items.has_next() {
        let item = items.following()?;
        if holds(run, &of[1], vec![item.clone()])? == wanted {
            return Ok(Some(item));
        }
    }
    Ok(None)
}

/// What `with` gives for each item.
fn collected(run: &mut Run<'_>, of: &Value, with: &Value) -> Result<Vec<Value>, Fault> {
    let mut found = Vec::new();
    each(run, of, |run, item| {
        run.grow(size_of::<Value>())?;
        found.push(run.call(with, vec![item])?);
        Ok(nothing())
    })?;
    Ok(found)
}

/// The first result of `with` that is something, or `other`.
fn result(run: &mut Run<'_>, of: &Value, with: &Value, other: &Value) -> Done {
    let items = Iterator::over(of).ok_or_else(null)?;
    while items.has_next() {
        let found = run.call(with, vec![items.following()?])?;
        if !found.is_null() {
            return Ok(found);
        }
    }
    Ok(other.clone())
}

/// Adds `item` to the list of `key`.
pub(super) fn grouped(run: &mut Run<'_>, groups: &mut Map, key: Value, item: Value) -> Done {
    let by = groups.by.clone();
    let found = groups.get(&key, &mut |one, two| run.order(by.as_ref(), one, two))?;
    if let Some(group) = found {
        run.grow(size_of::<Value>())?;
        list_of(&group)?.borrow_mut().push(item);
    } else {
        run.put_in(groups, key, Value::list(vec![item]))?;
    }
    Ok(nothing())
}

pub(super) fn over(of: &Value) -> Done {
    Ok(Value::object(Object::Iterator(
        Iterator::over(of).ok_or_else(null)?,
    )))
}

fn iterator(of: &[Value]) -> Result<&Iterator, Fault> {
    match super::given::object(of, 0)? {
        Object::Iterator(iterator) => Ok(iterator),
        _ => Err(null()),
    }
}

/// The items of a list.
pub(super) fn list_of(of: &Value) -> Result<&std::cell::RefCell<Vec<Value>>, Fault> {
    match of {
        Value::Object(object) => match &**object {
            Object::List(_, items) => Ok(items),
            _ => Err(null()),
        },
        _ => Err(null()),
    }
}

/// The items of a list that is about to grow or shrink.
pub(super) fn changing_list(of: &Value) -> Result<&std::cell::RefCell<Vec<Value>>, Fault> {
    if let Value::Object(object) = of
        && let Object::List(kind, _) = &**object
    {
        if *kind == ListKind::Sized {
            return Err(fixed());
        }
        replaceable(*kind)?;
    }
    list_of(of)
}

/// [`changing_list`] for one that is about to lose items: Java says nothing about why the values of a field cannot.
pub(super) fn shrinking_list(of: &Value) -> Result<&std::cell::RefCell<Vec<Value>>, Fault> {
    if let Value::Object(object) = of
        && let Object::List(ListKind::Field(_), _) = &**object
    {
        return Err(fixed());
    }
    changing_list(of)
}

/// The map under a view, or the set itself.
pub(super) fn under(of: &Value) -> Value {
    match of {
        Value::Object(object) => match &**object {
            Object::View(_, map) => map.clone(),
            _ => of.clone(),
        },
        _ => of.clone(),
    }
}

/// `add`: whether the collection holds more than before.
pub(super) fn add(run: &mut Run<'_>, to: &Value, item: Value) -> Done {
    let Value::Object(object) = to else {
        return Err(null());
    };
    match &**object {
        Object::List(kind, _) => {
            if *kind == ListKind::Deque && item.is_null() {
                return Err(null());
            }
            let items = changing_list(to)?;
            refuse_loop(to, &item)?;
            run.grow(size_of::<Value>())?;
            items.borrow_mut().push(item);
            Ok(is(true))
        }
        Object::Set(..) => {
            if !item.is_null() && run.map_find(to, &item)?.is_some() {
                changing(to)?;
                return Ok(is(false));
            }
            Ok(is(run.map_put(to, item, Value::Null)?.is_none()))
        }
        _ => Err(plain("UnsupportedOperationException")),
    }
}

pub(super) fn contains(run: &mut Run<'_>, of: &Value, item: &Value) -> Result<bool, Fault> {
    let is_view = |object: &Object| matches!(object, Object::View(crate::value::View::Keys, _));
    match of {
        Value::Object(object) if matches!(&**object, Object::Set(..)) || is_view(object) => {
            Ok(run.map_find(&under(of), item)?.is_some())
        }
        _ => {
            let items = crate::value::items(of).ok_or_else(null)?;
            for held in &items {
                run.step()?;
                if equal(held, item) {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

/// Keeps the items for which `with` holds, and says whether some went.
pub(super) fn keep(
    run: &mut Run<'_>,
    of: &Value,
    mut with: impl FnMut(&mut Run<'_>, &Value) -> Result<bool, Fault>,
) -> Done {
    let before = len(of).ok_or_else(null)?;
    let held = crate::value::items(of).ok_or_else(null)?;
    let mut going = Vec::new();
    for item in &held {
        run.step()?;
        going.push(!with(run, item)?);
    }
    if going.iter().all(|goes| !goes) {
        return Ok(is(false));
    }
    if list_of(of).is_ok() {
        let mut going = going.iter();
        changing_list(of)?
            .borrow_mut()
            .retain(|_| !going.next().copied().unwrap_or(false));
        return Ok(is(len(of) != Some(before)));
    }
    let map = under(of);
    // What a view shows is not always the key: the keys come in the same order.
    let keys: Vec<Value> = crate::run::access::map_of(&map)?
        .borrow()
        .keys()
        .cloned()
        .collect();
    for (key, _) in keys.iter().zip(&going).filter(|(_, goes)| **goes) {
        run.map_remove(&map, key)?;
    }
    Ok(is(true))
}

/// The items in an array of the same type as the given one, and at least as long: what is given is filled if it is long
/// enough.
fn into_array(run: &mut Run<'_>, of: &[Value]) -> Done {
    let items = items(of, 0)?;
    let Object::Array(class, given) = object(of, 1)? else {
        return Err(null());
    };
    let fits = |item: &Value| item.is_null() || is_a(item, class);
    if !items.iter().all(fits) {
        return Err(super::objects::wrong_item(class));
    }
    let mut given = given.borrow_mut();
    if given.len() < items.len() {
        run.grow(items.len() * size_of::<Value>())?;
        return Ok(Value::array(class.clone(), items));
    }
    // Java marks the end of the items with a null.
    if let Some(end) = given.get_mut(items.len()) {
        *end = Value::Null;
    }
    given[..items.len()].clone_from_slice(&items);
    Ok(of[1].clone())
}

fn array(run: &mut Run<'_>, of: &[Value]) -> Done {
    let items = items(of, 0)?;
    run.grow(items.len() * size_of::<Value>())?;
    Ok(Value::array(crate::types::Type::Def, items))
}

//! `Collections` and `Arrays`.

use super::{
    Done, Listed, Native,
    given::{int, is, items, nothing, object, value},
    iterables::{add, contains, list_of, over},
    lists::{extreme, search, sorted},
};
use crate::{
    fault::{Fault, thrown},
    map::{Kept, Map},
    run::{
        Run,
        access::{fixed, map_of},
    },
    value::{ListKind, MapKind, Object, Order, Value, equal, hash, show, walk},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.Collections",
        has: COLLECTIONS,
        constants: &[
            ("List EMPTY_LIST", || fixed_list(Vec::new())),
            ("Map EMPTY_MAP", || {
                Value::map(MapKind::Fixed, Map::new(Kept::Hashed))
            }),
            ("Set EMPTY_SET", || {
                Value::set(MapKind::Fixed, Map::new(Kept::Hashed))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Arrays",
        has: &[
            ("static List asList(Object[])", |_, of| {
                Ok(Value::object(Object::List(
                    ListKind::Sized,
                    items(of, 0)?.into(),
                )))
            }),
            ("static boolean deepEquals(Object[],Object[])", |_, of| {
                Ok(is(super::objects::deep(&of[0], &of[1])))
            }),
            ("static int deepHashCode(Object[])", |_, of| {
                Ok(Value::Int(if of[0].is_null() {
                    0
                } else {
                    deep_hash(&items(of, 0)?)
                }))
            }),
            ("static String deepToString(Object[])", |_, of| {
                Ok(Value::text(deep_text(&of[0])))
            }),
        ],
        ..Listed::PLAIN
    },
];

fn fixed_list(items: Vec<Value>) -> Value {
    Value::object(Object::List(ListKind::Fixed, items.into()))
}

/// The items of an array, if `of` is one.
fn array_of(of: &Value) -> Option<Vec<Value>> {
    match object(std::slice::from_ref(of), 0) {
        Ok(Object::Array(..)) => crate::value::items(of),
        _ => None,
    }
}

fn deep_hash(items: &[Value]) -> i32 {
    let next = |sum: i32, item: &Value| {
        let hash = match array_of(item) {
            Some(items) => walk::deeper(|| deep_hash(&items)),
            None if item.is_null() => 0,
            None => hash(item),
        };
        sum.wrapping_mul(31).wrapping_add(hash)
    };
    items.iter().fold(1, next)
}

fn deep_text(of: &Value) -> String {
    match array_of(of) {
        Some(items) => walk::deeper(|| {
            let mut to = "[".to_owned();
            for (at, item) in items.iter().enumerate() {
                let part = deep_text(item);
                if !walk::seen(part.len()) {
                    break;
                }
                to.push_str(if at > 0 { ", " } else { "" });
                to.push_str(&part);
            }
            to + "]"
        }),
        None => show(of),
    }
}

fn fixed_map(_: &mut Run<'_>, of: &[Value]) -> Done {
    copied(of, |map| Value::map(MapKind::Fixed, map))
}

fn fixed_set(_: &mut Run<'_>, of: &[Value]) -> Done {
    copied(of, |map| Value::set(MapKind::Fixed, map))
}

/// A copy that cannot be changed. Java's shows later changes of the first one.
fn copied(of: &[Value], as_what: impl Fn(Map) -> Value) -> Done {
    Ok(as_what(map_of(value(of, 0)?)?.borrow().clone()))
}

/// The list that a method is about to rearrange.
fn list(of: &[Value]) -> Result<&std::cell::RefCell<Vec<Value>>, Fault> {
    if matches!(object(of, 0)?, Object::List(ListKind::Fixed, _)) {
        return Err(fixed());
    }
    list_of(&of[0])
}

fn sort(run: &mut Run<'_>, of: &[Value]) -> Done {
    let list = list(of)?;
    let by = of.get(1).filter(|by| !by.is_null());
    let in_order = sorted(run, items(of, 0)?, by)?;
    *list.borrow_mut() = in_order;
    Ok(nothing())
}

/// Where the second list is in the first one.
fn place(of: &[Value], is_last: bool) -> Done {
    let (all, part) = (items(of, 0)?, items(of, 1)?);
    let is_at = |at: &usize| {
        all[*at..*at + part.len()]
            .iter()
            .zip(&part)
            .all(|(a, b)| equal(a, b))
    };
    let mut places = 0..(all.len() + 1).saturating_sub(part.len());
    let found = if is_last {
        places.rfind(is_at)
    } else {
        places.find(is_at)
    };
    Ok(found.map_or(Value::Int(-1), crate::run::count))
}

const COLLECTIONS: &[(&str, Native)] = &[
    ("static boolean addAll(Collection,def[])", |run, of| {
        let mut changed = false;
        for item in items(of, 1)? {
            changed |= matches!(add(run, &of[0], item)?, Value::Bool(true));
        }
        Ok(is(changed))
    }),
    ("static int binarySearch(List,def)", search),
    ("static int binarySearch(List,def,Comparator)", search),
    ("static void copy(List,List)", |_, of| {
        let new = items(of, 1)?;
        let mut to = list(of)?.borrow_mut();
        if new.len() > to.len() {
            return Err(thrown(
                "IndexOutOfBoundsException",
                "Source does not fit in dest",
            ));
        }
        for (place, item) in to.iter_mut().zip(new) {
            *place = item;
        }
        Ok(nothing())
    }),
    (
        "static boolean disjoint(Collection,Collection)",
        |run, of| {
            for item in items(of, 0)? {
                if contains(run, &of[1], &item)? {
                    return Ok(is(false));
                }
            }
            Ok(is(true))
        },
    ),
    ("static Iterator emptyIterator()", |_, _| {
        over(&fixed_list(Vec::new()))
    }),
    ("static List emptyList()", |_, _| Ok(fixed_list(Vec::new()))),
    ("static Map emptyMap()", |_, _| {
        Ok(Value::map(MapKind::Fixed, Map::new(Kept::Hashed)))
    }),
    ("static Set emptySet()", |_, _| {
        Ok(Value::set(MapKind::Fixed, Map::new(Kept::Hashed)))
    }),
    ("static void fill(List,def)", |_, of| {
        list(of)?.borrow_mut().fill(of[1].clone());
        Ok(nothing())
    }),
    ("static int frequency(Collection,def)", |_, of| {
        let found = items(of, 0)?
            .iter()
            .filter(|item| equal(item, &of[1]))
            .count();
        Ok(super::given::count(found))
    }),
    ("static int indexOfSubList(List,List)", |_, of| {
        place(of, false)
    }),
    ("static int lastIndexOfSubList(List,List)", |_, of| {
        place(of, true)
    }),
    ("static def max(Collection)", |run, of| extreme(run, of, 1)),
    ("static def max(Collection,Comparator)", |run, of| {
        extreme(run, of, 1)
    }),
    ("static def min(Collection)", |run, of| extreme(run, of, -1)),
    ("static def min(Collection,Comparator)", |run, of| {
        extreme(run, of, -1)
    }),
    ("static List nCopies(int,def)", |run, of| {
        let count = int(of, 0)?;
        let count = usize::try_from(count)
            .map_err(|_| thrown("IllegalArgumentException", format!("List length = {count}")))?;
        run.grow(count.saturating_mul(size_of::<Value>()))?;
        Ok(fixed_list(vec![of[1].clone(); count]))
    }),
    ("static boolean replaceAll(List,def,def)", |_, of| {
        let mut changed = false;
        for item in list(of)?
            .borrow_mut()
            .iter_mut()
            .filter(|item| equal(item, &of[1]))
        {
            *item = of[2].clone();
            changed = true;
        }
        Ok(is(changed))
    }),
    ("static void reverse(List)", |_, of| {
        list(of)?.borrow_mut().reverse();
        Ok(nothing())
    }),
    ("static Comparator reverseOrder()", |_, _| {
        let natural = super::functions::order(Order::Natural);
        Ok(super::functions::order(Order::Reversed(natural)))
    }),
    ("static Comparator reverseOrder(Comparator)", |_, of| {
        Ok(super::functions::order(Order::Reversed(
            value(of, 0)?.clone(),
        )))
    }),
    ("static void rotate(List,int)", |_, of| {
        let mut items = list(of)?.borrow_mut();
        let len = i64::try_from(items.len()).unwrap_or(i64::MAX);
        if len > 0 {
            let by = i64::from(int(of, 1)?).rem_euclid(len);
            items.rotate_right(usize::try_from(by).unwrap_or(0));
        }
        Ok(nothing())
    }),
    ("static void shuffle(List)", |run, of| {
        let mut items = list(of)?.borrow_mut();
        for at in (1..items.len()).rev() {
            let other = run.random_below(at + 1);
            items.swap(at, other);
        }
        Ok(nothing())
    }),
    ("static Set singleton(def)", |run, of| {
        let mut map = Map::new(Kept::Hashed);
        run.put_in(&mut map, of[0].clone(), Value::Null)?;
        Ok(Value::set(MapKind::Fixed, map))
    }),
    ("static List singletonList(def)", |_, of| {
        Ok(fixed_list(vec![of[0].clone()]))
    }),
    ("static Map singletonMap(def,def)", |run, of| {
        let mut map = Map::new(Kept::Hashed);
        run.put_in(&mut map, of[0].clone(), of[1].clone())?;
        Ok(Value::map(MapKind::Fixed, map))
    }),
    ("static void sort(List)", sort),
    ("static void sort(List,Comparator)", sort),
    ("static void swap(List,int,int)", |run, of| {
        let first = run.dynamic(&of[0], "get", vec![of[1].clone()])?;
        let second = run.dynamic(&of[0], "set", vec![of[2].clone(), first])?;
        run.dynamic(&of[0], "set", vec![of[1].clone(), second])?;
        Ok(nothing())
    }),
    (
        "static Collection unmodifiableCollection(Collection)",
        |_, of| Ok(fixed_list(items(of, 0)?)),
    ),
    ("static List unmodifiableList(List)", |_, of| {
        Ok(fixed_list(items(of, 0)?))
    }),
    ("static Map unmodifiableMap(Map)", fixed_map),
    ("static Set unmodifiableSet(Set)", fixed_set),
];

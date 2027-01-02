//! `List` and the classes that keep items in an order.

use super::{
    Done, Listed, Native,
    given::{count, int, is, items, nothing, object, or_null, value},
    iterables::{add, changing_list, list_of, over, shrinking_list},
    math::whole,
};
use crate::{
    fault::{Fault, null, plain, thrown},
    run::{
        Run,
        access::{refuse_loop, replaceable},
        dynamic::outside,
    },
    value::{ListKind, Object, Value, equal},
};

fn made(run: &mut Run<'_>, of: &[Value], kind: ListKind) -> Done {
    let items = if of.is_empty() {
        Vec::new()
    } else {
        items(of, 0)?
    };
    run.grow(items.len() * size_of::<Value>())?;
    Ok(Value::object(Object::List(kind, items.into())))
}

fn kind(of: &[Value]) -> Result<ListKind, Fault> {
    match object(of, 0)? {
        Object::List(kind, _) => Ok(*kind),
        _ => Err(null()),
    }
}

/// A place that an item stands at.
fn at(of: &[Value], argument: usize) -> Result<usize, Fault> {
    let (place, len) = (int(of, argument)?, list_of(&of[0])?.borrow().len());
    let found = usize::try_from(place).ok().filter(|at| *at < len);
    found.ok_or_else(|| outside(kind(of).unwrap_or(ListKind::Array), place, len))
}

/// A place between the items, or at an end.
fn between(of: &[Value], argument: usize) -> Result<usize, Fault> {
    let (place, len) = (int(of, argument)?, list_of(&of[0])?.borrow().len());
    let found = usize::try_from(place).ok().filter(|at| *at <= len);
    found.ok_or_else(|| {
        if matches!(kind(of), Ok(ListKind::Stack)) {
            let why = format!("{place} > {len}");
            return thrown("ArrayIndexOutOfBoundsException", why);
        }
        thrown(
            "IndexOutOfBoundsException",
            format!("Index: {place}, Size: {len}"),
        )
    })
}

const COPY: (&str, Native) = ("def clone()", |run, of| {
    let kind = kind(of)?;
    made(run, of, kind)
});

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.List",
        is: &["Collection"],
        has: LIST,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.AbstractCollection",
        is: &["Collection"],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.AbstractList",
        is: &["AbstractCollection", "List"],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.ArrayList",
        is: &["AbstractList"],
        makes: &[
            ("()", |run, of| made(run, of, ListKind::Array)),
            ("(Collection)", |run, of| made(run, of, ListKind::Array)),
        ],
        has: &[COPY, ("void trimToSize()", |_, _| Ok(nothing()))],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Queue",
        is: &["Collection"],
        has: &[
            ("def element()", |_, of| edge(of, false, false)),
            ("boolean offer(def)", |run, of| {
                add(run, &of[0], of[1].clone())
            }),
            ("def peek()", |_, of| {
                Ok(or_null(edge(of, false, false).ok()))
            }),
            ("def poll()", |_, of| {
                Ok(or_null(edge(of, false, true).ok()))
            }),
            ("def remove()", |_, of| edge(of, false, true)),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Deque",
        is: &["Queue"],
        has: DEQUE,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.LinkedList",
        is: &["AbstractList", "List", "Deque"],
        makes: &[
            ("()", |run, of| made(run, of, ListKind::Linked)),
            ("(Collection)", |run, of| made(run, of, ListKind::Linked)),
        ],
        has: &[COPY],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.ArrayDeque",
        is: &["AbstractCollection", "Deque"],
        makes: &[
            ("()", |run, of| made(run, of, ListKind::Deque)),
            ("(Collection)", |run, of| made(run, of, ListKind::Deque)),
        ],
        has: &[COPY],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Vector",
        is: &["AbstractList"],
        makes: &[
            ("()", |run, of| made(run, of, ListKind::Stack)),
            ("(Collection)", |run, of| made(run, of, ListKind::Stack)),
        ],
        has: &[
            COPY,
            ("void addElement(def)", |run, of| {
                add(run, &of[0], of[1].clone())?;
                Ok(nothing())
            }),
            ("def elementAt(int)", |_, of| {
                let (at, items) = (int(of, 1)?, list_of(&of[0])?.borrow());
                let item = usize::try_from(at).ok().and_then(|at| items.get(at));
                item.cloned().ok_or_else(|| {
                    let why = if at < 0 {
                        format!("Array index out of range: {at}")
                    } else {
                        format!("{at} >= {}", items.len())
                    };
                    thrown("ArrayIndexOutOfBoundsException", why)
                })
            }),
            ("def firstElement()", |_, of| edge(of, false, false)),
            ("def lastElement()", |_, of| edge(of, true, false)),
            ("void removeAllElements()", |_, of| {
                changing_list(&of[0])?.borrow_mut().clear();
                Ok(nothing())
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Stack",
        is: &["Vector"],
        makes: &[("()", |run, of| made(run, of, ListKind::Stack))],
        has: &[
            ("def push(def)", |run, of| {
                add(run, &of[0], of[1].clone())?;
                Ok(of[1].clone())
            }),
            ("def pop()", |_, of| {
                edge(of, true, true).map_err(|_| plain("EmptyStackException"))
            }),
            ("def peek()", |_, of| {
                edge(of, true, false).map_err(|_| plain("EmptyStackException"))
            }),
            ("boolean empty()", |_, of| {
                Ok(is(list_of(&of[0])?.borrow().is_empty()))
            }),
            ("int search(def)", |_, of| {
                let items = list_of(&of[0])?.borrow();
                let found = items.iter().rev().position(|item| equal(item, &of[1]));
                Ok(found.map_or(Value::Int(-1), |at| crate::run::count(at + 1)))
            }),
        ],
        ..Listed::PLAIN
    },
];

const LIST: &[(&str, Native)] = &[
    ("void add(int,def)", |run, of| {
        let items = changing_list(&of[0])?;
        let at = between(of, 1)?;
        refuse_loop(&of[0], &of[2])?;
        run.grow(size_of::<Value>())?;
        items.borrow_mut().insert(at, of[2].clone());
        Ok(nothing())
    }),
    ("boolean addAll(int,Collection)", |run, of| {
        let new = items(of, 2)?;
        let items = changing_list(&of[0])?;
        let at = between(of, 1)?;
        new.iter().try_for_each(|item| refuse_loop(&of[0], item))?;
        run.grow(new.len() * size_of::<Value>())?;
        let is_some = !new.is_empty();
        items.borrow_mut().splice(at..at, new);
        Ok(is(is_some))
    }),
    ("def get(int)", |_, of| {
        let at = at(of, 1)?;
        Ok(or_null(list_of(&of[0])?.borrow().get(at).cloned()))
    }),
    ("int indexOf(def)", |_, of| {
        let found = list_of(&of[0])?
            .borrow()
            .iter()
            .position(|item| equal(item, &of[1]));
        Ok(found.map_or(Value::Int(-1), crate::run::count))
    }),
    ("int lastIndexOf(def)", |_, of| {
        let found = list_of(&of[0])?
            .borrow()
            .iter()
            .rposition(|item| equal(item, &of[1]));
        Ok(found.map_or(Value::Int(-1), crate::run::count))
    }),
    ("def remove(int)", |_, of| {
        let items = shrinking_list(&of[0])?;
        let at = at(of, 1)?;
        Ok(items.borrow_mut().remove(at))
    }),
    ("void replaceAll(UnaryOperator)", |run, of| {
        let mut new = Vec::new();
        for item in items(of, 0)? {
            new.push(run.call(&of[1], vec![item])?);
        }
        writable(of)?;
        new.iter().try_for_each(|item| refuse_loop(&of[0], item))?;
        *list_of(&of[0])?.borrow_mut() = new;
        Ok(nothing())
    }),
    ("def set(int,def)", |_, of| {
        writable(of)?;
        let at = at(of, 1)?;
        refuse_loop(&of[0], &of[2])?;
        let mut items = list_of(&of[0])?.borrow_mut();
        Ok(std::mem::replace(&mut items[at], of[2].clone()))
    }),
    ("int getLength()", |_, of| {
        Ok(count(list_of(&of[0])?.borrow().len()))
    }),
    ("void sort(Comparator)", |run, of| {
        writable(of)?;
        let sorted = sorted(run, items(of, 0)?, Some(&of[1]).filter(|by| !by.is_null()))?;
        *list_of(&of[0])?.borrow_mut() = sorted;
        Ok(nothing())
    }),
    ("List subList(int,int)", |_, of| {
        let (from, to, len) = (int(of, 1)?, int(of, 2)?, list_of(&of[0])?.borrow().len());
        let refused = |why: String| Err(thrown("IndexOutOfBoundsException", why));
        let Ok(start) = usize::try_from(from) else {
            return refused(format!("fromIndex = {from}"));
        };
        let Some(stop) = usize::try_from(to).ok().filter(|to| *to <= len) else {
            return if to < from {
                Err(swapped(from, to))
            } else {
                refused(format!("toIndex = {to}"))
            };
        };
        if start > stop {
            return Err(swapped(from, to));
        }
        let part = list_of(&of[0])?.borrow()[start..stop].to_vec();
        Ok(Value::object(Object::List(ListKind::Fixed, part.into())))
    }),
    ("Object getByPath(String)", |run, of| {
        super::maps::by_path(run, of, false)
    }),
    ("Object getByPath(String,Object)", |run, of| {
        super::maps::by_path(run, of, true)
    }),
];

fn swapped(from: i32, to: i32) -> Fault {
    thrown(
        "IllegalArgumentException",
        format!("fromIndex({from}) > toIndex({to})"),
    )
}

/// Refuses a list whose items cannot be replaced.
fn writable(of: &[Value]) -> Result<(), Fault> {
    replaceable(kind(of)?)
}

const DEQUE: &[(&str, Native)] = &[
    ("void addFirst(def)", first),
    ("void addLast(def)", |run, of| {
        add(run, &of[0], of[1].clone())?;
        Ok(nothing())
    }),
    ("Iterator descendingIterator()", |_, of| {
        let mut items = items(of, 0)?;
        items.reverse();
        over(&Value::list(items))
    }),
    ("def getFirst()", |_, of| edge(of, false, false)),
    ("def getLast()", |_, of| edge(of, true, false)),
    ("boolean offerFirst(def)", |run, of| {
        first(run, of)?;
        Ok(is(true))
    }),
    ("boolean offerLast(def)", |run, of| {
        add(run, &of[0], of[1].clone())
    }),
    ("def peekFirst()", |_, of| {
        Ok(or_null(edge(of, false, false).ok()))
    }),
    ("def peekLast()", |_, of| {
        Ok(or_null(edge(of, true, false).ok()))
    }),
    ("def pollFirst()", |_, of| {
        Ok(or_null(edge(of, false, true).ok()))
    }),
    ("def pollLast()", |_, of| {
        Ok(or_null(edge(of, true, true).ok()))
    }),
    ("def pop()", |_, of| edge(of, false, true)),
    ("void push(def)", first),
    ("boolean remove(def)", |_, of| remove(of, false)),
    ("def removeFirst()", |_, of| edge(of, false, true)),
    ("boolean removeFirstOccurrence(def)", |_, of| {
        remove(of, false)
    }),
    ("def removeLast()", |_, of| edge(of, true, true)),
    ("boolean removeLastOccurrence(def)", |_, of| {
        remove(of, true)
    }),
];

/// Puts an item before the others.
fn first(run: &mut Run<'_>, of: &[Value]) -> Done {
    let items = changing_list(&of[0])?;
    if kind(of)? == ListKind::Deque {
        value(of, 1)?;
    }
    refuse_loop(&of[0], &of[1])?;
    run.grow(size_of::<Value>())?;
    items.borrow_mut().insert(0, of[1].clone());
    Ok(nothing())
}

/// The first or the last item, which may be taken out.
fn edge(of: &[Value], is_last: bool, takes: bool) -> Done {
    let mut items = list_of(&of[0])?.borrow_mut();
    let at = if is_last {
        items.len().checked_sub(1)
    } else {
        Some(0)
    };
    let at = at.filter(|at| *at < items.len());
    let at = at.ok_or_else(|| plain("NoSuchElementException"))?;
    Ok(if takes {
        items.remove(at)
    } else {
        items[at].clone()
    })
}

fn remove(of: &[Value], is_last: bool) -> Done {
    let mut items = changing_list(&of[0])?.borrow_mut();
    let is_it = |item: &Value| equal(item, &of[1]);
    let found = if is_last {
        items.iter().rposition(is_it)
    } else {
        items.iter().position(is_it)
    };
    if let Some(at) = found {
        items.remove(at);
    }
    Ok(is(found.is_some()))
}

/// `items` in the order of `by`, which keeps the order of equals as Java's sort does.
pub(super) fn sorted(
    run: &mut Run<'_>,
    items: Vec<Value>,
    by: Option<&Value>,
) -> Result<Vec<Value>, Fault> {
    run.grow(items.len() * size_of::<Value>())?;
    let mut parts: Vec<Vec<Value>> = items.into_iter().map(|item| vec![item]).collect();
    // An order may fail, which the standard library's sort cannot pass on: this one merges.
    while parts.len() > 1 {
        let mut merged = Vec::with_capacity(parts.len().div_ceil(2));
        let mut left = parts.into_iter();
        while let Some(one) = left.next() {
            merged.push(match left.next() {
                Some(two) => merge(run, one, two, by)?,
                None => one,
            });
        }
        parts = merged;
    }
    Ok(parts.pop().unwrap_or_default())
}

fn merge(
    run: &mut Run<'_>,
    one: Vec<Value>,
    two: Vec<Value>,
    by: Option<&Value>,
) -> Result<Vec<Value>, Fault> {
    let mut merged = Vec::with_capacity(one.len() + two.len());
    let (mut one, mut two) = (one.into_iter().peekable(), two.into_iter().peekable());
    while let (Some(left), Some(right)) = (one.peek(), two.peek()) {
        run.step()?;
        // Java asks for the later one first.
        let is_left = run.order(by, right, left)?.is_ge();
        merged.extend(if is_left { one.next() } else { two.next() });
    }
    merged.extend(one);
    merged.extend(two);
    Ok(merged)
}

/// Where `item` is in a sorted list, or where it belongs: `-(place) - 1`.
pub(super) fn search(run: &mut Run<'_>, of: &[Value]) -> Done {
    let items = items(of, 0)?;
    let by = of.get(2).filter(|by| !by.is_null());
    let (mut low, mut high) = (0, items.len());
    while low < high {
        let middle = usize::midpoint(low, high.saturating_sub(1));
        match run.order(by, &items[middle], &of[1])? {
            std::cmp::Ordering::Less => low = middle + 1,
            std::cmp::Ordering::Greater => high = middle,
            std::cmp::Ordering::Equal => return Ok(count(middle)),
        }
    }
    let place = i32::try_from(low).unwrap_or(i32::MAX);
    Ok(Value::Int(-place - 1))
}

/// The greatest or the least item.
pub(super) fn extreme(run: &mut Run<'_>, of: &[Value], sign: i32) -> Done {
    let by = of.get(1).filter(|by| !by.is_null());
    let mut items = items(of, 0)?.into_iter();
    let mut best = items
        .next()
        .ok_or_else(|| plain("NoSuchElementException"))?;
    for item in items {
        if whole(run.order(by, &item, &best)?) == sign {
            best = item;
        }
    }
    Ok(best)
}

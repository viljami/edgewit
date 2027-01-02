//! `Vector` and `Stack`, the lists from before Java had others.

use super::{
    Listed,
    given::{int, is, nothing},
    iterables::{add, changing_list, list_of},
    lists::{COPY, edge, made, remove},
};
use crate::{
    fault::{Fault, plain, thrown},
    run::{access::refuse_loop, dynamic::outside},
    value::{ListKind, Value, equal},
};

/// The refusal of a place that a `Vector` does not have.
fn beyond(at: i32, len: usize) -> Fault {
    if at < 0 {
        return outside(ListKind::Stack, at, len);
    }
    thrown("ArrayIndexOutOfBoundsException", format!("{at} >= {len}"))
}

pub(super) static CLASSES: &[Listed] = &[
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
                item.cloned().ok_or_else(|| beyond(at, items.len()))
            }),
            ("def firstElement()", |_, of| edge(of, false, false)),
            ("def lastElement()", |_, of| edge(of, true, false)),
            ("void insertElementAt(def,int)", |run, of| {
                let (at, mut items) = (int(of, 2)?, changing_list(&of[0])?.borrow_mut());
                refuse_loop(&of[0], &of[1])?;
                let place = usize::try_from(at).ok().filter(|at| *at <= items.len());
                let place = place.ok_or_else(|| {
                    let why = format!("{at} > {}", items.len());
                    thrown("ArrayIndexOutOfBoundsException", why)
                })?;
                run.grow(size_of::<Value>())?;
                items.insert(place, of[1].clone());
                Ok(nothing())
            }),
            ("boolean removeElement(def)", |_, of| remove(of, false)),
            ("void removeElementAt(int)", |_, of| {
                let (at, mut items) = (int(of, 1)?, changing_list(&of[0])?.borrow_mut());
                let place = usize::try_from(at).map_err(|_| {
                    let why = format!("Array index out of range: {at}");
                    thrown("ArrayIndexOutOfBoundsException", why)
                })?;
                if place >= items.len() {
                    return Err(beyond(at, items.len()));
                }
                items.remove(place);
                Ok(nothing())
            }),
            ("void setElementAt(def,int)", |_, of| {
                let (at, mut items) = (int(of, 2)?, changing_list(&of[0])?.borrow_mut());
                refuse_loop(&of[0], &of[1])?;
                let len = items.len();
                let item = usize::try_from(at).ok().and_then(|at| items.get_mut(at));
                *item.ok_or_else(|| beyond(at, len))? = of[1].clone();
                Ok(nothing())
            }),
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

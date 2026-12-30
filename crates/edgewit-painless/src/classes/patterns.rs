//! `Pattern` and `Matcher`.

use std::{cell::RefCell, sync::Arc};

use super::{
    Done, Listed, Native,
    given::{int, is, object, text, this},
    text::{byte_of, unit_of},
};
use crate::{
    fault::{Fault, null, thrown},
    pattern::{Found, Matcher, Pattern},
    run::Run,
    types::Type,
    value::{Object, Value, show},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.regex.Pattern",
        has: PATTERN,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.regex.Matcher",
        has: MATCHER,
        ..Listed::PLAIN
    },
];

fn pattern(of: &[Value], at: usize) -> Result<&Arc<Pattern>, Fault> {
    match object(of, at)? {
        Object::Pattern(pattern) => Ok(pattern),
        _ => Err(null()),
    }
}

fn matcher(of: &[Value]) -> Result<&RefCell<Matcher>, Fault> {
    match object(of, 0)? {
        Object::Matcher(matcher) => Ok(matcher),
        _ => Err(null()),
    }
}

/// What each flag counts for in `Pattern.flags()`.
const FLAGS: [(char, i32); 8] = [
    ('i', 2),
    ('x', 4),
    ('m', 8),
    ('l', 16),
    ('s', 32),
    ('u', 64),
    ('c', 128),
    // Unicode's kinds of letters come with its cases.
    ('U', 256 | 64),
];

const PATTERN: &[(&str, Native)] = &[
    ("int flags()", |_, of| {
        let given = &pattern(of, 0)?.flags;
        let known = FLAGS.iter().filter(|(flag, _)| given.contains(*flag));
        Ok(Value::Int(known.fold(0, |all, (_, of)| all | of)))
    }),
    ("Matcher matcher(CharSequence)", |_, of| {
        let (pattern, text) = (pattern(of, 0)?.clone(), text(of, 1)?);
        let matcher = Matcher {
            pattern,
            text,
            next: 0,
            found: None,
        };
        Ok(Value::object(Object::Matcher(RefCell::new(matcher))))
    }),
    ("String pattern()", |_, of| {
        Ok(Value::text(pattern(of, 0)?.source.as_str()))
    }),
    ("static String quote(String)", |_, of| {
        Ok(Value::text(format!("\\Q{}\\E", text(of, 0)?)))
    }),
    ("String[] split(CharSequence)", |run, of| split(run, of, 0)),
    ("String[] split(CharSequence,int)", |run, of| {
        split(run, of, int(of, 2)?)
    }),
    ("Stream splitAsStream(CharSequence)", |run, of| {
        let parts = split(run, of, 0)?;
        Ok(super::streams::of(
            crate::value::items(&parts).unwrap_or_default(),
        ))
    }),
    ("Predicate asPredicate()", |_, of| {
        let name = "matcher_finds".into();
        Ok(Value::object(Object::Function(
            crate::value::Function::Bound(of[0].clone(), name),
        )))
    }),
    // What `asPredicate` calls; no script can name it without the pattern.
    ("boolean matcher_finds(CharSequence)", |_, of| {
        Ok(is(pattern(of, 0)?.find(&text(of, 1)?, 0, false)?.is_some()))
    }),
];

/// The parts of a text between the places where the pattern is.
fn split(run: &mut Run<'_>, of: &[Value], limit: i32) -> Done {
    let (pattern, whole) = (pattern(of, 0)?.clone(), text(of, 1)?);
    let most = usize::try_from(limit).ok().filter(|limit| *limit > 0);
    let (mut parts, mut from, mut next) = (Vec::new(), 0, 0);
    while most.is_none_or(|most| parts.len() + 1 < most) && next <= whole.len() {
        run.step()?;
        let Some(Some((start, end))) = pattern.find(&whole, next, false)?.map(|found| found[0])
        else {
            break;
        };
        next = after(&whole, start, end);
        // Nothing found at the start makes no empty part.
        if end == 0 {
            continue;
        }
        run.grow(size_of::<Value>())?;
        parts.push(Value::text(&whole[from..start]));
        from = end;
    }
    if parts.is_empty() {
        return Ok(Value::array(
            Type::class("String"),
            vec![Value::Text(whole)],
        ));
    }
    parts.push(Value::text(&whole[from..]));
    if limit == 0 {
        while parts
            .last()
            .is_some_and(|part| matches!(part, Value::Text(part) if part.is_empty()))
        {
            parts.pop();
        }
    }
    run.grow(whole.len())?;
    Ok(Value::array(Type::class("String"), parts))
}

/// Where to look after something was found: a letter on if it was empty.
fn after(text: &str, start: usize, end: usize) -> usize {
    if start < end {
        return end;
    }
    text[end..]
        .chars()
        .next()
        .map_or(end + 1, |letter| end + letter.len_utf8())
}

const MATCHER: &[(&str, Native)] = &[
    ("int end()", |_, of| place(of, 0, false)),
    ("int end(int)", |_, of| place(of, int(of, 1)?, false)),
    ("boolean find()", |_, of| {
        let mut matcher = matcher(of)?.borrow_mut();
        let (text, next) = (matcher.text.clone(), matcher.next);
        let found = if next > text.len() {
            None
        } else {
            matcher.pattern.find(&text, next, false)?
        };
        if let Some(Some((start, end))) = found.as_ref().map(|found| found[0]) {
            matcher.next = after(&text, start, end);
        }
        let has_found = found.is_some();
        matcher.found = found;
        Ok(is(has_found))
    }),
    ("boolean find(int)", |_, of| {
        let mut matcher = matcher(of)?.borrow_mut();
        let start = usize::try_from(int(of, 1)?).ok();
        let start = start.filter(|start| *start <= super::text::len(&matcher.text));
        let start =
            start.ok_or_else(|| thrown("IndexOutOfBoundsException", "Illegal start index"))?;
        let text = matcher.text.clone();
        let found = matcher.pattern.find(&text, byte_of(&text, start), false)?;
        if let Some(Some((start, end))) = found.as_ref().map(|found| found[0]) {
            matcher.next = after(&text, start, end);
        }
        matcher.found = found;
        Ok(is(matcher.found.is_some()))
    }),
    ("String group()", |_, of| group(of, 0)),
    ("String group(int)", |_, of| group(of, int(of, 1)?)),
    ("String namedGroup(String)", |_, of| {
        let name = text(of, 1)?;
        let at = matcher(of)?.borrow().pattern.group(&name);
        let at = at.and_then(|at| i32::try_from(at).ok()).ok_or_else(|| {
            thrown(
                "IllegalArgumentException",
                format!("No group with name <{name}>"),
            )
        })?;
        group(of, at)
    }),
    ("int groupCount()", |_, of| {
        Ok(crate::run::count(matcher(of)?.borrow().pattern.groups()))
    }),
    ("boolean lookingAt()", |_, of| {
        let mut matcher = matcher(of)?.borrow_mut();
        let found = matcher.pattern.find(&matcher.text, 0, false)?;
        matcher.found = found.filter(|found| found[0].is_some_and(|(start, _)| start == 0));
        if let Some(Some((start, end))) = matcher.found.as_ref().map(|found| found[0]) {
            matcher.next = after(&matcher.text, start, end);
        }
        Ok(is(matcher.found.is_some()))
    }),
    ("boolean matches()", |_, of| {
        let mut matcher = matcher(of)?.borrow_mut();
        let found = matcher.pattern.find(&matcher.text, 0, true)?;
        matcher.found = found;
        matcher.next = matcher.text.len();
        Ok(is(matcher.found.is_some()))
    }),
    ("Pattern pattern()", |_, of| {
        Ok(Value::object(Object::Pattern(
            matcher(of)?.borrow().pattern.clone(),
        )))
    }),
    ("static String quoteReplacement(String)", |_, of| {
        Ok(Value::text(
            text(of, 0)?.replace('\\', "\\\\").replace('$', "\\$"),
        ))
    }),
    ("String replaceAll(String)", |run, of| {
        replace(run, of, false)
    }),
    ("String replaceFirst(String)", |run, of| {
        replace(run, of, true)
    }),
    ("Matcher reset()", |_, of| {
        let mut matcher = matcher(of)?.borrow_mut();
        matcher.next = 0;
        matcher.found = None;
        drop(matcher);
        this(of)
    }),
    ("int start()", |_, of| place(of, 0, true)),
    ("int start(int)", |_, of| place(of, int(of, 1)?, true)),
];

/// Where a group was found.
fn part(matcher: &Matcher, group: i32) -> Result<Option<(usize, usize)>, Fault> {
    let found = matcher.found.as_ref();
    let found = found.ok_or_else(|| thrown("IllegalStateException", "No match found"))?;
    let part = usize::try_from(group).ok().and_then(|at| found.get(at));
    part.copied()
        .ok_or_else(|| thrown("IndexOutOfBoundsException", format!("No group {group}")))
}

fn group(of: &[Value], group: i32) -> Done {
    let matcher = matcher(of)?.borrow();
    let part = part(&matcher, group)?;
    Ok(part.map_or(Value::Null, |(start, end)| {
        Value::text(&matcher.text[start..end])
    }))
}

fn place(of: &[Value], group: i32, is_start: bool) -> Done {
    let matcher = matcher(of)?.borrow();
    let part = part(&matcher, group)?;
    let at = part.map(|(start, end)| unit_of(&matcher.text, if is_start { start } else { end }));
    Ok(at.map_or(Value::Int(-1), crate::run::count))
}

/// `$1`, `${name}` and `\$` in what replaces a match.
fn filled(
    run: &Run<'_>,
    with: &str,
    text: &str,
    found: &Found,
    pattern: &Pattern,
) -> Result<String, Fault> {
    let illegal = |why: String| thrown("IllegalArgumentException", why);
    let part = |at: usize| {
        found
            .get(at)
            .copied()
            .flatten()
            .map_or("", |(start, end)| &text[start..end])
    };
    let (mut to, mut letters) = (String::new(), with.chars().peekable());
    while let Some(letter) = letters.next() {
        run.fits(to.len())?;
        match letter {
            '\\' => to.push(
                letters
                    .next()
                    .ok_or_else(|| illegal("character to be escaped is missing".to_owned()))?,
            ),
            '$' if letters.peek() == Some(&'{') => {
                let name: String = letters
                    .by_ref()
                    .skip(1)
                    .take_while(|of| *of != '}')
                    .collect();
                match name.chars().next() {
                    None => {
                        let why = "named capturing group has 0 length name";
                        return Err(illegal(why.to_owned()));
                    }
                    Some(first) if first.is_ascii_digit() => {
                        let why = "starts with digit character";
                        return Err(illegal(format!("capturing group name {{{name}}} {why}")));
                    }
                    Some(_) => {}
                }
                let group = pattern.group(&name);
                let group =
                    group.ok_or_else(|| illegal(format!("No group with name {{{name}}}")))?;
                to.push_str(part(group));
            }
            '$' => {
                let Some(digit) = letters.next() else {
                    let why = "Illegal group reference: group index is missing";
                    return Err(illegal(why.to_owned()));
                };
                let digit = digit.to_digit(10);
                let digit = digit.ok_or_else(|| illegal("Illegal group reference".to_owned()))?;
                let mut group = usize::try_from(digit).unwrap_or(0);
                if group > pattern.groups() {
                    return Err(thrown(
                        "IndexOutOfBoundsException",
                        format!("No group {group}"),
                    ));
                }
                // Further digits belong to it as long as there is such a group.
                while let Some(digit) = letters.peek().and_then(|digit| digit.to_digit(10)) {
                    let longer = group * 10 + usize::try_from(digit).unwrap_or(0);
                    if longer > pattern.groups() {
                        break;
                    }
                    group = longer;
                    letters.next();
                }
                to.push_str(part(group));
            }
            letter => to.push(letter),
        }
    }
    Ok(to)
}

/// Writes something else for each match, or for the first one.
fn each_replaced(
    run: &mut Run<'_>,
    text: &Arc<str>,
    pattern: &Pattern,
    is_first: bool,
    mut with: impl FnMut(&mut Run<'_>, Found) -> Result<String, Fault>,
) -> Done {
    let (mut to, mut from, mut next) = (String::new(), 0, 0);
    while next <= text.len() {
        run.step()?;
        let Some(found) = pattern.find(text, next, false)? else {
            break;
        };
        let Some((start, end)) = found[0] else {
            break;
        };
        to.push_str(&text[from..start]);
        let new = with(run, found)?;
        run.fits(to.len() + new.len())?;
        to.push_str(&new);
        from = end;
        next = after(text, start, end);
        if is_first {
            break;
        }
    }
    to.push_str(&text[from..]);
    Ok(Value::text(to))
}

fn replace(run: &mut Run<'_>, of: &[Value], is_first: bool) -> Done {
    let (pattern, text_of) = {
        let matcher = matcher(of)?.borrow();
        (matcher.pattern.clone(), matcher.text.clone())
    };
    let new = text(of, 1)?;
    each_replaced(run, &text_of, &pattern, is_first, |run, found| {
        filled(run, &new, &text_of, &found, &pattern)
    })
}

/// Painless's `"text".replaceAll(/pattern/, matcher -> …)`.
pub(super) fn replaced(run: &mut Run<'_>, of: &[Value], is_first: bool) -> Done {
    let (whole, pattern) = (text(of, 0)?, pattern(of, 1)?.clone());
    each_replaced(run, &whole, &pattern, is_first, |run, found| {
        let matcher = Matcher {
            pattern: pattern.clone(),
            text: whole.clone(),
            next: 0,
            found: Some(found),
        };
        let matcher = Value::object(Object::Matcher(RefCell::new(matcher)));
        Ok(show(&run.call(&of[2], vec![matcher])?))
    })
}

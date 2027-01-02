//! `String`, `StringBuilder` and what else holds letters.

use std::cell::RefCell;

use super::{
    Done, Listed, Native, format,
    given::{builder, count, int, is, items, nothing, text, this, value},
    text as letters,
};
use crate::{
    fault::{Fault, thrown},
    run::Run,
    types::{Num, Type},
    value::{Object, Value, equal, show},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.lang.CharSequence",
        has: &[
            ("char charAt(int)", |_, of| {
                Ok(Value::Char(letters::at(&text(of, 0)?, int(of, 1)?)?))
            }),
            ("IntStream chars()", |_, of| {
                let units = letters::units(&text(of, 0)?);
                Ok(super::streams::ints(
                    units.into_iter().map(i32::from).collect(),
                ))
            }),
            ("IntStream codePoints()", |_, of| {
                let points = text(of, 0)?;
                let points = points.chars().map(|letter| u32::from(letter).cast_signed());
                Ok(super::streams::ints(points.collect()))
            }),
            ("int length()", |_, of| {
                Ok(count(letters::len(&text(of, 0)?)))
            }),
            ("String replaceAll(Pattern,Function)", |run, of| {
                super::patterns::replaced(run, of, false)
            }),
            ("String replaceFirst(Pattern,Function)", |run, of| {
                super::patterns::replaced(run, of, true)
            }),
            ("CharSequence subSequence(int,int)", part),
            ("String toString()", |_, of| {
                Ok(Value::text(show(value(of, 0)?)))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.String",
        is: &["CharSequence", "Comparable", "Object"],
        makes: &[("()", |_, _| Ok(Value::text("")))],
        has: STRING,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Appendable",
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.StringBuilder",
        is: &["CharSequence", "Appendable", "Comparable", "Object"],
        makes: &[("()", made), ("(CharSequence)", made)],
        has: BUILDER,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.StringBuffer",
        is: &["StringBuilder"],
        makes: &[("()", made), ("(CharSequence)", made)],
        ..Listed::PLAIN
    },
];

const STRING: &[(&str, Native)] = &[
    ("int codePointAt(int)", |_, of| {
        Ok(Value::Int(letters::code_point(&text(of, 0)?, int(of, 1)?)?))
    }),
    ("int compareTo(String)", |_, of| {
        Ok(Value::Int(letters::difference(
            &text(of, 0)?,
            &text(of, 1)?,
        )))
    }),
    ("int compareToIgnoreCase(String)", |_, of| {
        let (one, two) = (
            letters::folded(&text(of, 0)?),
            letters::folded(&text(of, 1)?),
        );
        Ok(Value::Int(letters::difference(&one, &two)))
    }),
    ("String concat(String)", |_, of| {
        Ok(Value::text([text(of, 0)?, text(of, 1)?].concat()))
    }),
    ("boolean contains(CharSequence)", |_, of| {
        Ok(is(text(of, 0)?.contains(&*text(of, 1)?)))
    }),
    ("boolean contentEquals(CharSequence)", |_, of| {
        Ok(is(text(of, 0)? == text(of, 1)?))
    }),
    ("static String copyValueOf(char[])", |_, of| {
        Ok(Value::text(spelled(&items(of, 0)?)))
    }),
    ("String decodeBase64()", |_, of| {
        super::base64::decoded_text(&text(of, 0)?)
    }),
    ("String encodeBase64()", |_, of| {
        Ok(Value::text(super::base64::encode(
            text(of, 0)?.as_bytes(),
            false,
            true,
        )))
    }),
    ("String[] splitOnToken(String)", |run, of| {
        split(run, of, -1)
    }),
    ("String[] splitOnToken(String,int)", |run, of| {
        split(run, of, int(of, 2)?)
    }),
    ("boolean endsWith(String)", |_, of| {
        Ok(is(text(of, 0)?.ends_with(&*text(of, 1)?)))
    }),
    ("boolean equalsIgnoreCase(String)", |_, of| {
        if of[1].is_null() {
            return Ok(is(false));
        }
        Ok(is(
            letters::folded(&text(of, 0)?) == letters::folded(&text(of, 1)?)
        ))
    }),
    ("static String format(String,def[])", |run, of| {
        Ok(Value::text(format::format(
            run,
            &text(of, 0)?,
            &items(of, 1)?,
        )?))
    }),
    ("static String format(Locale,String,def[])", |run, of| {
        Ok(Value::text(format::format(
            run,
            &text(of, 1)?,
            &items(of, 2)?,
        )?))
    }),
    ("int indexOf(String)", |_, of| {
        Ok(Value::Int(letters::find(&text(of, 0)?, &text(of, 1)?, 0)))
    }),
    ("int indexOf(String,int)", |_, of| {
        Ok(Value::Int(letters::find(
            &text(of, 0)?,
            &text(of, 1)?,
            int(of, 2)?,
        )))
    }),
    ("boolean isEmpty()", |_, of| Ok(is(text(of, 0)?.is_empty()))),
    ("static String join(CharSequence,Iterable)", |run, of| {
        Ok(Value::text(joined(run, &items(of, 1)?, &text(of, 0)?)?))
    }),
    ("int lastIndexOf(String)", |_, of| {
        Ok(Value::Int(letters::find_last(
            &text(of, 0)?,
            &text(of, 1)?,
            None,
        )))
    }),
    ("int lastIndexOf(String,int)", |_, of| {
        Ok(Value::Int(letters::find_last(
            &text(of, 0)?,
            &text(of, 1)?,
            Some(int(of, 2)?),
        )))
    }),
    ("String replace(CharSequence,CharSequence)", |run, of| {
        let (whole, old, new) = (text(of, 0)?, text(of, 1)?, text(of, 2)?);
        let count = whole.matches(&*old).count();
        run.fits(
            (whole.len() - count * old.len()).saturating_add(count.saturating_mul(new.len())),
        )?;
        Ok(Value::text(whole.replace(&*old, &new)))
    }),
    ("boolean startsWith(String)", |_, of| {
        Ok(is(text(of, 0)?.starts_with(&*text(of, 1)?)))
    }),
    ("boolean startsWith(String,int)", |_, of| {
        let (whole, from) = (text(of, 0)?, int(of, 2)?);
        let rest = letters::part(&whole, from, None);
        Ok(is(rest.is_ok_and(|rest| {
            text(of, 1).is_ok_and(|start| rest.starts_with(&*start))
        })))
    }),
    ("String substring(int)", part),
    ("String substring(int,int)", part),
    ("char[] toCharArray()", |run, of| {
        let units = letters::units(&text(of, 0)?);
        run.grow(units.len() * size_of::<Value>())?;
        Ok(Value::array(
            Type::Num(Num::Char),
            units.into_iter().map(Value::Char).collect(),
        ))
    }),
    ("ingest: String sha1()", |run, of| run.help("sha1", of)),
    ("ingest: String sha256()", |run, of| run.help("sha256", of)),
    ("String toLowerCase()", lower),
    ("String toLowerCase(Locale)", lower),
    ("String toUpperCase()", upper),
    ("String toUpperCase(Locale)", upper),
    ("String trim()", |_, of| {
        Ok(Value::text(letters::trimmed(&text(of, 0)?)))
    }),
    ("static String valueOf(def)", |_, of| {
        Ok(Value::text(match super::given::object(of, 0) {
            Ok(Object::Array(Type::Num(Num::Char), letters)) => spelled(&letters.borrow()),
            _ => show(&of[0]),
        }))
    }),
];

const BUILDER: &[(&str, Native)] = &[
    ("StringBuilder append(def)", |run, of| {
        add(run, of, usize::MAX, &show(&of[1]))
    }),
    ("StringBuilder append(CharSequence,int,int)", |run, of| {
        let part = letters::part(&show(&of[1]), int(of, 2)?, Some(int(of, 3)?));
        let part = part.map_err(|fault| Fault {
            class: "IndexOutOfBoundsException",
            ..fault
        })?;
        add(run, of, usize::MAX, &part)
    }),
    ("StringBuilder appendCodePoint(int)", |run, of| {
        let letter = u32::try_from(int(of, 1)?).ok().and_then(char::from_u32);
        let letter = letter.ok_or_else(|| crate::fault::plain("IllegalArgumentException"))?;
        add(run, of, usize::MAX, letter.encode_utf8(&mut [0; 4]))
    }),
    ("int capacity()", |_, of| {
        // Java starts with room for 16 letters more; how it grows then is left out.
        Ok(count(super::text::len(&builder(of)?.borrow()) + 16))
    }),
    ("int codePointAt(int)", |_, of| {
        Ok(Value::Int(letters::code_point(
            &builder(of)?.borrow(),
            int(of, 1)?,
        )?))
    }),
    ("StringBuilder delete(int,int)", |_, of| {
        let end = letters::len(&builder(of)?.borrow());
        let to = int(of, 2)?.min(i32::try_from(end).unwrap_or(i32::MAX));
        change(of, int(of, 1)?, to, "")
    }),
    ("StringBuilder deleteCharAt(int)", |_, of| {
        let at = int(of, 1)?;
        letters::at(&builder(of)?.borrow(), at)?;
        change(of, at, at + 1, "")
    }),
    ("int indexOf(String)", |_, of| {
        Ok(Value::Int(letters::find(
            &builder(of)?.borrow(),
            &text(of, 1)?,
            0,
        )))
    }),
    ("int indexOf(String,int)", |_, of| {
        Ok(Value::Int(letters::find(
            &builder(of)?.borrow(),
            &text(of, 1)?,
            int(of, 2)?,
        )))
    }),
    ("StringBuilder insert(int,def)", |run, of| {
        let at = int(of, 1)?;
        let len = letters::len(&builder(of)?.borrow());
        let place = usize::try_from(at).ok().filter(|at| *at <= len);
        let place = place.ok_or_else(|| {
            let why = format!("Range [{at}, {len}) out of bounds for length {len}");
            thrown("StringIndexOutOfBoundsException", why)
        })?;
        add(run, of, place, &show(&of[2]))
    }),
    ("int lastIndexOf(String)", |_, of| {
        Ok(Value::Int(letters::find_last(
            &builder(of)?.borrow(),
            &text(of, 1)?,
            None,
        )))
    }),
    ("int lastIndexOf(String,int)", |_, of| {
        Ok(Value::Int(letters::find_last(
            &builder(of)?.borrow(),
            &text(of, 1)?,
            Some(int(of, 2)?),
        )))
    }),
    ("StringBuilder replace(int,int,String)", |run, of| {
        let new = text(of, 3)?;
        run.grow(new.len())?;
        let end = letters::len(&builder(of)?.borrow());
        let to = int(of, 2)?.min(i32::try_from(end).unwrap_or(i32::MAX));
        change(of, int(of, 1)?, to, &new)
    }),
    ("StringBuilder reverse()", |_, of| {
        let reversed = builder(of)?.borrow().chars().rev().collect();
        *builder(of)?.borrow_mut() = reversed;
        this(of)
    }),
    ("void setCharAt(int,char)", |_, of| {
        let at = int(of, 1)?;
        letters::at(&builder(of)?.borrow(), at)?;
        change(of, at, at + 1, &show(&of[2]))?;
        Ok(nothing())
    }),
    ("void setLength(int)", |run, of| {
        let wanted = int(of, 1)?;
        let wanted = usize::try_from(wanted).map_err(|_| {
            let why = format!("String index out of range: {wanted}");
            thrown("StringIndexOutOfBoundsException", why)
        })?;
        run.grow(wanted)?;
        let mut units = letters::units(&builder(of)?.borrow());
        units.resize(wanted, 0);
        *builder(of)?.borrow_mut() = letters::from_units(&units);
        Ok(nothing())
    }),
    ("String substring(int)", part),
    ("String substring(int,int)", part),
    ("int compareTo(def)", |_, of| {
        Ok(Value::Int(letters::difference(
            &text(of, 0)?,
            &text(of, 1)?,
        )))
    }),
];

/// The texts of `items` with `between` between them.
pub(super) fn joined(run: &mut Run<'_>, items: &[Value], between: &str) -> Result<String, Fault> {
    let mut to = String::new();
    for (at, item) in items.iter().enumerate() {
        run.step()?;
        let item = show(item);
        run.fits(to.len() + between.len() + item.len())?;
        if at > 0 {
            to.push_str(between);
        }
        to.push_str(&item);
    }
    Ok(to)
}

fn part(_: &mut Run<'_>, of: &[Value]) -> Done {
    let to = of.get(2).and_then(Value::as_int);
    Ok(Value::text(letters::part(&text(of, 0)?, int(of, 1)?, to)?))
}

fn lower(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(Value::text(text(of, 0)?.to_lowercase()))
}

fn upper(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(Value::text(text(of, 0)?.to_uppercase()))
}

/// The text of `char`s.
fn spelled(of: &[Value]) -> String {
    let units: Vec<u16> = of
        .iter()
        .filter_map(|unit| match unit {
            Value::Char(unit) => Some(*unit),
            _ => None,
        })
        .collect();
    letters::from_units(&units)
}

/// Cuts a text at every `token`, `limit` times at most. Without a limit, empty parts at the end go.
fn split(run: &mut Run<'_>, of: &[Value], limit: i32) -> Done {
    let (whole, token) = (text(of, 0)?, text(of, 1)?);
    if token.is_empty() || whole.is_empty() {
        let only = vec![Value::Text(whole)];
        return Ok(Value::array(Type::class("String"), only));
    }
    let most = usize::try_from(limit).ok().filter(|limit| *limit > 0);
    let count = whole.matches(&*token).count() + 1;
    let count = most.map_or(count, |most| most.min(count));
    run.grow(count * size_of::<Value>() + whole.len())?;
    let parts = match most {
        Some(most) => whole.splitn(most, &*token).map(Value::text).collect(),
        None => whole.split(&*token).map(Value::text).collect(),
    };
    Ok(Value::array(Type::class("String"), parts))
}

fn made(run: &mut Run<'_>, of: &[Value]) -> Done {
    let start = if of.is_empty() {
        "".into()
    } else {
        text(of, 0)?
    };
    run.grow(start.len())?;
    Ok(Value::object(Object::Builder(RefCell::new(
        start.to_string(),
    ))))
}

/// Writes `new` into a builder at unit `at`.
fn add(run: &mut Run<'_>, of: &[Value], at: usize, new: &str) -> Done {
    run.grow(new.len())?;
    let mut text = builder(of)?.borrow_mut();
    let place = if at == usize::MAX {
        text.len()
    } else {
        letters::byte_of(&text, at)
    };
    text.insert_str(place, new);
    drop(text);
    this(of)
}

/// Writes `new` over a part of a builder.
fn change(of: &[Value], from: i32, to: i32, new: &str) -> Done {
    let mut text = builder(of)?.borrow_mut();
    let len = letters::len(&text);
    let range = usize::try_from(from).ok().zip(usize::try_from(to).ok());
    let Some((start, stop)) = range.filter(|(start, stop)| start <= stop) else {
        return Err(refused(from, to, len));
    };
    let (start, stop) = (
        letters::byte_of(&text, start),
        letters::byte_of(&text, stop),
    );
    text.replace_range(start..stop, new);
    drop(text);
    this(of)
}

fn refused(from: i32, to: i32, len: usize) -> Fault {
    let why = format!("Range [{from}, {to}) out of bounds for length {len}");
    thrown("StringIndexOutOfBoundsException", why)
}

/// `Objects.equals` of two arguments.
pub(super) const EQUALS: Native = |_, of| Ok(is(equal(&of[0], &of[1])));

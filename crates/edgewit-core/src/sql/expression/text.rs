//! The string functions.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/#string>

use std::cmp::Ordering;

use super::{
    Dialect,
    eval::Context,
    signature::{Function, Gives, STRING},
    value::Val,
};

const PART: &str = "{[STRING,INTEGER],[STRING,INTEGER,INTEGER]}";

pub const FUNCTIONS: &[Function] = &[
    Function::new(&["upper"], STRING, Gives::Text, |_, args| {
        Ok(args[0].text().to_uppercase().into())
    }),
    Function::new(&["lower"], STRING, Gives::Text, |_, args| {
        Ok(args[0].text().to_lowercase().into())
    }),
    Function::new(&["trim"], STRING, Gives::Text, |_, args| {
        Ok(args[0].text().trim().into())
    }),
    Function::new(&["ltrim"], STRING, Gives::Text, |_, args| {
        Ok(args[0].text().trim_start().into())
    }),
    Function::new(&["rtrim"], STRING, Gives::Text, |_, args| {
        Ok(args[0].text().trim_end().into())
    }),
    // SQL counts bytes, PPL characters.
    Function::new(&["length"], STRING, Gives::Integer, |context, args| {
        let text = args[0].text();
        Ok(count(match context.dialect {
            Dialect::Sql => text.len(),
            Dialect::Ppl => text.encode_utf16().count(),
        }))
    }),
    Function::new(&["concat"], "{[STRING...]}", Gives::Text, |_, args| {
        Ok(args.iter().map(Val::text).collect::<String>().into())
    }),
    Function::new(
        &["concat_ws"],
        "{[STRING,STRING...]}",
        Gives::Text,
        |_, args| {
            let parts: Vec<String> = args[1..].iter().map(Val::text).collect();
            Ok(parts.join(&args[0].text()).into())
        },
    ),
    Function::new(
        &["substring", "substr"],
        PART,
        Gives::Text,
        |context, args| Ok(substring(context, args)),
    ),
    Function::new(&["left"], "{[STRING,INTEGER]}", Gives::Text, |_, args| {
        Ok(args[0]
            .text()
            .chars()
            .take(size(&args[1]))
            .collect::<String>()
            .into())
    }),
    Function::new(&["right"], "{[STRING,INTEGER]}", Gives::Text, |_, args| {
        let text = args[0].text();
        let skip = text.chars().count().saturating_sub(size(&args[1]));
        Ok(text.chars().skip(skip).collect::<String>().into())
    }),
    Function::new(
        &["locate"],
        "{[STRING,STRING],[STRING,STRING,INTEGER]}",
        Gives::Integer,
        |_, args| {
            Ok(place(
                &args[0].text(),
                &args[1].text(),
                args.get(2).map_or(1, size),
            ))
        },
    ),
    Function::new(
        &["position"],
        "{[STRING,STRING]}",
        Gives::Integer,
        |_, args| Ok(place(&args[0].text(), &args[1].text(), 1)),
    ),
    Function::new(
        &["replace"],
        "{[STRING,STRING,STRING]}",
        Gives::Text,
        |_, args| {
            Ok(args[0]
                .text()
                .replace(&args[1].text(), &args[2].text())
                .into())
        },
    ),
    Function::new(&["reverse"], STRING, Gives::Text, |_, args| {
        Ok(args[0].text().chars().rev().collect::<String>().into())
    }),
    Function::new(&["ascii"], STRING, Gives::Integer, |_, args| {
        Ok(args[0]
            .text()
            .chars()
            .next()
            .map_or(0, |first| i64::from(u32::from(first)))
            .into())
    }),
    Function::new(
        &["strcmp"],
        "{[STRING,STRING]}",
        Gives::Integer,
        |_, args| {
            Ok(match args[0].text().cmp(&args[1].text()) {
                Ordering::Less => -1,
                Ordering::Equal => 0,
                Ordering::Greater => 1,
            }
            .into())
        },
    ),
];

fn count(number: usize) -> Val {
    i64::try_from(number).unwrap_or(i64::MAX).into()
}

/// A number of characters, none for a negative one.
fn size(value: &Val) -> usize {
    value
        .whole()
        .and_then(|size| usize::try_from(size).ok())
        .unwrap_or_default()
}

/// Where `part` starts in `text` from the character `from` on, counted from 1, or 0 where it does not.
fn place(part: &str, text: &str, from: usize) -> Val {
    let Some(skipped) = from.checked_sub(1) else {
        return 0.into();
    };
    let start = text
        .char_indices()
        .nth(skipped)
        .map_or(text.len(), |(at, _)| at);
    match text[start..].find(part) {
        Some(at) => count(text[..start + at].chars().count() + 1),
        None => 0.into(),
    }
}

/// `substring(text, start[, length])`, from 1. In SQL a negative start counts from the end and 0 is no place; in PPL
/// the places before the text are empty.
fn substring(context: &Context, args: &[Val]) -> Val {
    let text: Vec<char> = args[0].text().chars().collect();
    let all = i64::try_from(text.len()).unwrap_or(i64::MAX);
    let start = args[1].whole().unwrap_or_default();
    let length = args.get(2).and_then(Val::whole);
    let (from, to) = match context.dialect {
        Dialect::Sql => {
            let from = match start {
                0 => return "".into(),
                start if start > 0 => start - 1,
                start => all.saturating_add(start),
            };
            if from < 0 {
                return "".into();
            }
            (from, from.saturating_add(length.unwrap_or(all)))
        }
        Dialect::Ppl => {
            let from = start.saturating_sub(1);
            (
                from,
                length.map_or(all, |length| from.saturating_add(length)),
            )
        }
    };
    let place = |at: i64| usize::try_from(at.clamp(0, all)).unwrap_or_default();
    let (from, to) = (place(from), place(to));
    let part = text.get(from..to).unwrap_or_default();
    part.iter().collect::<String>().into()
}

#[cfg(test)]
mod tests;

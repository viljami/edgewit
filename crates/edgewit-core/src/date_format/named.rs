//! OpenSearch's built-in formats, by their `snake_case` and `camelCase` names.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/#built-in-formats>

use std::{collections::HashMap, iter::Peekable, str::Chars, sync::LazyLock};

use super::table::TABLE;
use crate::java_time::{Item, Locale, Number, Pattern, Sign, Style, ZoneForm, push};

/// A built-in format.
pub(crate) struct Named {
    pub write: Pattern,
    pub read: Pattern,
}

static NAMED: LazyLock<HashMap<&str, Named>> = LazyLock::new(|| {
    let pattern = |text: &str, style: Style| {
        Pattern::of(items(&mut text.chars().peekable()), Locale::ROOT, style)
    };
    TABLE
        .into_iter()
        .map(|(name, write, read, style)| {
            let read = if read.is_empty() { write } else { read };
            let named = Named {
                write: pattern(write, style),
                read: pattern(read, style),
            };
            (name, named)
        })
        .collect()
});

/// The built-in format of this name in `snake_case`.
pub(crate) fn named(name: &str) -> Option<&'static Named> {
    NAMED.get(name)
}

/// `name` in `snake_case` when it is written in `camelCase`.
pub(crate) fn snake(name: &str) -> String {
    if name.contains('_') {
        return name.to_owned();
    }
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

/// The pieces of the table's notation up to the end or the `]` of a section.
fn items(chars: &mut Peekable<Chars<'_>>) -> Vec<Item> {
    let mut out = Vec::new();
    while let Some(ch) = chars.next() {
        let item = match ch {
            ']' => break,
            '[' => Item::Optional(items(chars)),
            '%' => Item::AnyCase,
            'Z' => Item::Zone(ZoneForm::Any),
            'O' => Item::Zone(ZoneForm::Offset),
            'C' => Item::Zone(ZoneForm::Colon),
            'X' => Item::Offset('X', 1),
            'y' | 'M' | 'd' | 'D' | 'H' | 'm' | 's' | 'x' | 'w' | 'e' | 'S' => {
                let least = width(chars);
                let most = match chars.next_if_eq(&'~') {
                    Some(_) => width(chars),
                    None => least,
                };
                numbered(ch, least, most)
            }
            ch => Item::Text(ch.to_string()),
        };
        push(&mut out, item);
    }
    out
}

fn width(chars: &mut Peekable<Chars<'_>>) -> usize {
    let mut width = 0;
    while let Some(digit) = chars.peek().and_then(|ch| ch.to_digit(10)) {
        chars.next();
        width = width * 10 + digit as usize;
    }
    width
}

fn numbered(field: char, least: usize, most: usize) -> Item {
    if field == 'S' {
        return Item::Fraction { least, most };
    }
    let sign = match (field, least) {
        ('y' | 'x', 4) if most > least => Sign::PastLeast,
        ('y', 1) => Sign::Minus,
        _ if most == 19 => Sign::Minus,
        _ => Sign::Never,
    };
    Item::Number(Number {
        // The built-in formats count years through, without an era.
        field: if field == 'y' { 'u' } else { field },
        least,
        most,
        sign,
    })
}

#[cfg(test)]
mod tests;

//! PPL's functions of texts that SQL does not have (ADR 0415): what a text is, digests, regular expressions and address
//! ranges.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/functions/string/>

use std::{cell::RefCell, fmt::Write, rc::Rc};

use sha2::Digest;

use super::{
    conditions,
    eval::{Bad, Context},
    signature::{Function, Gives},
    value::Val,
};
use crate::{analysis::budget::Budget, java_regex::JavaRegex};

mod address;

const ONE: &str = "{[ANY]}";
const DIGESTED: &str = "{[STRING]|[BINARY]}";

pub const FUNCTIONS: &[Function] = &[
    Function::new(&["isempty"], ONE, Gives::Boolean, |_, args| {
        Ok(args[0].text().is_empty().into())
    })
    .with_nulls(),
    Function::new(&["isblank"], ONE, Gives::Boolean, |_, args| {
        Ok(args[0].text().trim_matches(' ').is_empty().into())
    })
    .with_nulls(),
    Function::new(&["ispresent"], ONE, Gives::Boolean, |_, args| {
        Ok((!args[0].is_null()).into())
    })
    .with_nulls(),
    Function::new(&["md5"], DIGESTED, Gives::Text, |_, args| {
        Ok(digest::<md5::Md5>(&args[0]))
    }),
    Function::new(&["sha1"], DIGESTED, Gives::Text, |_, args| {
        Ok(digest::<sha1::Sha1>(&args[0]))
    }),
    Function::new(&["sha2"], "{[STRING,WHOLE]}", Gives::Text, |_, args| {
        Ok(match args[1].whole().unwrap_or_default() {
            224 => digest::<sha2::Sha224>(&args[0]),
            256 => digest::<sha2::Sha256>(&args[0]),
            384 => digest::<sha2::Sha384>(&args[0]),
            512 => digest::<sha2::Sha512>(&args[0]),
            other => {
                return Err(Bad::illegal(format!(
                    "Unsupported SHA2 algorithm: {other}. Only 224, 256, 384, and 512 are supported."
                )));
            }
        })
    }),
    Function::new(
        &["regexp_match", "regex_match"],
        "{[STRING,STRING]}",
        Gives::Boolean,
        |_, args| Ok(regex(&args[1].text())?.matches(&args[0].text()).into()),
    ),
    Function::new(
        &["replace", "regexp_replace"],
        "{[STRING,STRING,STRING]}",
        Gives::Text,
        replaced,
    ),
    Function::new(
        &["like"],
        "{[STRING,STRING,BOOLEAN]}",
        Gives::Boolean,
        |_, args| {
            let is_exact = args[2] == Val::Bool(true);
            let (text, pattern) = (args[0].text(), args[1].text());
            Ok(if is_exact {
                conditions::like_exactly(&text, &pattern)
            } else {
                conditions::like(&text, &pattern)
            }
            .into())
        },
    ),
    Function::new(
        &["cidrmatch"],
        "{[IP,STRING]|[STRING,STRING]|[BINARY,STRING]}",
        Gives::Boolean,
        |_, args| address::is_within(&args[0].text(), &args[1].text()).map(Val::Bool),
    ),
];

/// The digest of a text's UTF-8 in hexadecimal.
fn digest<D: Digest>(text: &Val) -> Val {
    let mut out = String::new();
    for byte in D::digest(text.text().as_bytes()) {
        // Writing to a `String` does not fail.
        let _ = write!(out, "{byte:02x}");
    }
    out.into()
}

thread_local! {
    /// The last pattern read here: most calls have the same one for every row.
    static LAST: RefCell<Option<(String, Rc<JavaRegex>)>> = const { RefCell::new(None) };
}

/// The regular expression that `pattern` writes.
pub fn regex(pattern: &str) -> Result<Rc<JavaRegex>, Bad> {
    LAST.with_borrow_mut(|last| {
        if let Some((read, regex)) = last
            && read == pattern
        {
            return Ok(Rc::clone(regex));
        }
        let regex = JavaRegex::new(pattern, "").map(Rc::new).map_err(|error| {
            Bad::illegal(format!(
                "Invalid regex pattern '{pattern}': {}",
                error.reason
            ))
        })?;
        *last = Some((pattern.to_owned(), Rc::clone(&regex)));
        Ok(regex)
    })
}

/// `args[0]` with what the pattern matches replaced; `\1` and `$1` stand for a group.
fn replaced(_: &Context, args: &[Val]) -> Result<Val, Bad> {
    let regex = regex(&args[1].text())?;
    let with = java_groups(&args[2].text());
    let with = regex
        .replacement(&with)
        .map_err(|error| Bad::illegal(error.reason))?;
    let mut budget = Budget::default();
    let text = regex.replace(&args[0].text(), &with, true, &mut budget);
    if budget.is_spent() {
        return Err(Bad::illegal("The text with its replacements is too long"));
    }
    Ok(text.into())
}

/// `text` with each `\1` as `$1`.
fn java_groups(text: &str) -> String {
    let mut out = String::new();
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        let is_group = letter == '\\' && letters.peek().is_some_and(char::is_ascii_digit);
        out.push(if is_group { '$' } else { letter });
    }
    out
}

#[cfg(test)]
mod tests;

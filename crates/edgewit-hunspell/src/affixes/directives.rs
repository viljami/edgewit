//! The directives of an affix file besides its rules.

use crate::{
    case::units,
    convert::Conversions,
    error::Error,
    flags::{Flag, Style},
    lines::{self, Lines},
};

/// The directives that stems depend on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Directives {
    /// `NEEDAFFIX`: a word or an affix with this flag is only one with another affix.
    pub needs_affix: Flag,
    /// `ONLYINCOMPOUND`: a part of longer words.
    pub only_in_compound: Flag,
    /// `CIRCUMFIX`: a prefix and a suffix that come together.
    pub circumfix: Flag,
    /// `COMPLEXPREFIXES`: a word takes two prefixes, not two suffixes.
    pub two_prefixes: bool,
    /// `FULLSTRIP`: an affix can be all of a word.
    pub full_strip: bool,
    /// `CHECKSHARPS`: `SS` can stand for `ß`.
    pub sharp_s: bool,
    /// `IGNORE`: letters that do not count.
    pub ignored: Vec<u16>,
    /// `ICONV`
    pub input: Option<Conversions>,
    /// `OCONV`
    pub output: Option<Conversions>,
    /// `LANG`, such as `tr_TR`.
    language: String,
    /// `AF`: sets of flags that words name by number.
    aliases: Option<Vec<String>>,
    /// `AM`: what `AF` is for descriptions of words.
    descriptions: Option<Vec<String>>,
}

impl Directives {
    /// Reads a line that begins with `word`, and those that belong to it. What only spelling checkers need is skipped.
    pub fn read(
        &mut self,
        word: &str,
        line: &str,
        lines: &mut Lines<'_>,
        style: Style,
    ) -> Result<(), Error> {
        let flag = || style.one(lines::argument(line)?);
        match word {
            "AF" => alias(&mut self.aliases, line, |line| {
                lines::words(line).get(1).copied().unwrap_or_default()
            })?,
            "AM" => alias(&mut self.descriptions, line, |line| &line[2..])?,
            "NEEDAFFIX" | "PSEUDOROOT" => self.needs_affix = flag()?,
            "ONLYINCOMPOUND" => self.only_in_compound = flag()?,
            "CIRCUMFIX" => self.circumfix = flag()?,
            "COMPLEXPREFIXES" => self.two_prefixes |= line == word,
            "FULLSTRIP" => self.full_strip = true,
            "CHECKSHARPS" => self.sharp_s = true,
            "IGNORE" => self.ignored = units(lines::argument(line)?),
            "ICONV" => self.input = Some(Conversions::read(lines, lines::number(line)?)?),
            "OCONV" => self.output = Some(Conversions::read(lines, lines::number(line)?)?),
            "LANG" => {
                lines::argument(line)?.clone_into(&mut self.language);
            }
            "REP" => drop(lines.rules(lines::number(line)?, 3, usize::MAX)?),
            "MAP" => drop(lines.rules(lines::number(line)?, 2, usize::MAX)?),
            "BREAK" | "COMPOUNDRULE" => drop(lines.rules(lines::number(line)?, 2, 2)?),
            "CHECKCOMPOUNDPATTERN" => drop(lines.rules(lines::number(line)?, 0, usize::MAX)?),
            _ => {}
        }
        Ok(())
    }

    /// Whether `I` is the capital of `ı`, as in Turkish and Azeri.
    pub fn is_turkic(&self) -> bool {
        let code = self.language.split('_').next();
        matches!(code, Some("tr" | "az"))
    }

    /// The flags that `text` stands for: those of an `AF` line, when the file has any.
    pub fn alias<'a>(&'a self, text: &'a str) -> Result<&'a str, Error> {
        numbered(self.aliases.as_deref(), text).unwrap_or(Ok(text))
    }

    /// The description that `text` stands for, when it is the number of an `AM` line.
    pub fn description<'a>(&'a self, text: &'a str) -> Result<&'a str, Error> {
        match lines::integer(text.trim()) {
            Ok(_) => numbered(self.descriptions.as_deref(), text.trim()).unwrap_or(Ok(text)),
            Err(_) => Ok(text),
        }
    }
}

/// The first line has the number of those that follow, each with `value`.
fn alias<'a>(
    list: &mut Option<Vec<String>>,
    line: &'a str,
    value: impl Fn(&'a str) -> &'a str,
) -> Result<(), Error> {
    if let Some(list) = list {
        list.push(value(line).to_owned());
    } else {
        lines::number(line)?;
        *list = Some(Vec::new());
    }
    Ok(())
}

/// The line of `list` with the number `text`; `None` when there are no lines.
fn numbered<'a>(list: Option<&'a [String]>, text: &str) -> Option<Result<&'a str, Error>> {
    let list = list.filter(|list| !list.is_empty())?;
    let found = lines::integer(text).and_then(|number| {
        usize::try_from(number)
            .ok()
            .and_then(|number| list.get(number.checked_sub(1)?))
            .map(String::as_str)
            .ok_or_else(|| Error::new(format!("Bad flag alias number:{number}")))
    });
    Some(found)
}

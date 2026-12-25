//! An affix file: what a language puts before and after its words, and how a dictionary is written.

use std::collections::BTreeMap;

use crate::{
    case::{self, units},
    condition::Condition,
    encoding::Charset,
    error::Error,
    flags::{Flag, SetId, Sets, Style, UNSET},
    lines::{self, Lines},
};
use directives::Directives;

pub mod directives;

/// How far into the file its encoding and the style of its flags are looked for.
const PROLOGUE: usize = 30 * 1024 - 1;

const UTF8_MARK: [u8; 3] = [0xEF, 0xBB, 0xBF];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Prefix,
    Suffix,
}

/// One rule: a word that ends or begins as `condition` says loses `strip` and gets the affix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    /// The words with this flag take the affix.
    pub flag: Flag,
    pub strip: Vec<u16>,
    pub condition: Condition,
    /// Whether the word can take a prefix and a suffix both.
    pub crosses: bool,
    /// The flags that the word gets with the affix.
    pub adds: SetId,
}

/// The number of a rule.
pub type RuleId = usize;

/// The affixes of one kind, in order: a suffix from its last letter to its first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    rules: Vec<(Vec<u16>, Vec<RuleId>)>,
    /// The flags that words get with one of these affixes, and by which they take another.
    seconds: Vec<Flag>,
}

impl Table {
    /// The rules of every affix that `letters` begin with, the shortest first.
    pub fn at_start_of(
        &self,
        mut letters: impl Iterator<Item = u16>,
    ) -> impl Iterator<Item = (usize, &[RuleId])> {
        let mut left = self.rules.as_slice();
        let mut length = 0;
        let mut ended = false;
        std::iter::from_fn(move || {
            while !ended {
                let here = left.first().filter(|(affix, _)| affix.len() == length);
                let found = here.map(|(_, rules)| (length, rules.as_slice()));
                match letters.next() {
                    Some(letter) => {
                        left = &left[usize::from(found.is_some())..];
                        let start = left.partition_point(|(affix, _)| affix[length] < letter);
                        let end = left.partition_point(|(affix, _)| affix[length] <= letter);
                        left = &left[start..end];
                        length += 1;
                        ended = left.is_empty();
                    }
                    None => ended = true,
                }
                if found.is_some() {
                    return found;
                }
            }
            None
        })
    }

    /// Whether a word that has this flag's affix can take another of the kind.
    pub fn is_second(&self, flag: Flag) -> bool {
        self.seconds.binary_search(&flag).is_ok()
    }
}

/// What an affix file says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Affixes {
    pub rules: Vec<Rule>,
    pub prefixes: Table,
    pub suffixes: Table,
    pub sets: Sets,
    pub directives: Directives,
    pub charset: Charset,
    pub style: Style,
    pub ignore_case: bool,
}

impl Affixes {
    pub fn read(bytes: &[u8], ignore_case: bool) -> Result<Self, Error> {
        let marked = bytes.strip_prefix(&UTF8_MARK);
        let bytes = marked.unwrap_or(bytes);
        let (charset, style) = prologue(bytes, marked.is_some())?;
        let text = charset.decode(bytes);
        let mut affixes = Self {
            rules: Vec::new(),
            prefixes: Table::default(),
            suffixes: Table::default(),
            sets: Sets::default(),
            directives: Directives::default(),
            charset,
            style,
            ignore_case,
        };
        let mut tables = [BTreeMap::new(), BTreeMap::new()];
        let mut lines = Lines::new(&text);
        while let Some(line) = lines.next() {
            let line = line.trim_matches(|letter| letter <= ' ');
            match lines::words(line)[0] {
                "" => {}
                "PFX" => affixes.group(Kind::Prefix, line, &mut lines, &mut tables[0])?,
                "SFX" => affixes.group(Kind::Suffix, line, &mut lines, &mut tables[1])?,
                "SET" => once("SET", &charset, &Charset::named(lines::argument(line)?)?)?,
                "FLAG" => once("FLAG", &style, &Style::of(line, charset)?)?,
                word => affixes.directives.read(word, line, &mut lines, style)?,
            }
        }
        let [prefixes, suffixes] = tables;
        affixes.prefixes.rules = prefixes.into_iter().collect();
        affixes.suffixes.rules = suffixes.into_iter().collect();
        for table in [&mut affixes.prefixes, &mut affixes.suffixes] {
            table.seconds.sort_unstable();
            table.seconds.dedup();
        }
        Ok(affixes)
    }

    /// The rules after a line such as `SFX A Y 2`.
    fn group(
        &mut self,
        kind: Kind,
        header: &str,
        lines: &mut Lines<'_>,
        table: &mut BTreeMap<Vec<u16>, Vec<RuleId>>,
    ) -> Result<(), Error> {
        let [_, name, crosses, count, ..] = lines::words(header)[..] else {
            return Err(Error::syntax(header));
        };
        let count = lines::integer(count)
            .map_err(|_| Error::new(format!("Affix rule header expected; got {header}")))?;
        for words in lines.rules(count, 4, usize::MAX)? {
            if words[1] != name {
                return Err(Error::new(format!(
                    "Affix rule mismatch. Header: {header}; rule: {}",
                    words.join(" ")
                )));
            }
            let (affix, flags) = match words[3].rsplit_once('/') {
                Some((affix, flags)) => (affix, self.flags(flags)?),
                None => (words[3], Vec::new()),
            };
            let strip = units(if words[2] == "0" { "" } else { words[2] });
            let condition = Condition::read(kind, &strip, words.get(4).unwrap_or(&"."));
            let mut affix = self.clean(&units(if affix == "0" { "" } else { affix }));
            let seconds = match kind {
                Kind::Prefix => &mut self.prefixes.seconds,
                Kind::Suffix => {
                    affix.reverse();
                    &mut self.suffixes.seconds
                }
            };
            seconds.extend(&flags);
            table.entry(affix).or_default().push(self.rules.len());
            self.rules.push(Rule {
                flag: self.style.one(words[1])?,
                strip,
                condition,
                crosses: crosses == "Y",
                adds: self.sets.add(flags)?,
            });
        }
        Ok(())
    }

    /// The flags of a word or an affix, which can be the number of an `AF` line.
    pub fn flags(&self, text: &str) -> Result<Vec<Flag>, Error> {
        self.style.all(self.directives.alias(text)?)
    }

    /// A word as it is looked up: without the letters to ignore, converted, and in lower case when case does not count.
    pub fn clean(&self, word: &[u16]) -> Vec<u16> {
        let ignored = &self.directives.ignored;
        let mut word: Vec<u16> = word
            .iter()
            .copied()
            .filter(|unit| !ignored.contains(unit))
            .collect();
        if let Some(conversions) = &self.directives.input {
            word = conversions.apply(&word);
        }
        if self.ignore_case {
            for unit in &mut word {
                *unit = self.fold(*unit);
            }
        }
        word
    }

    /// `unit` in lower case, as the language of the dictionary has it.
    pub fn fold(&self, unit: u16) -> u16 {
        // `I` and `ı`
        if self.directives.is_turkic() && unit == 0x49 {
            return 0x131;
        }
        case::lower(unit)
    }

    /// Whether a word gets `flag` with the affix of `rule`.
    pub fn adds(&self, rule: Option<RuleId>, flag: Flag) -> bool {
        flag != UNSET && rule.is_some_and(|rule| self.sets.has(self.rules[rule].adds, flag))
    }
}

/// The encoding and the flags of the file, which the first of its lines name.
fn prologue(bytes: &[u8], is_utf8: bool) -> Result<(Charset, Style), Error> {
    let start = &bytes[..bytes.len().min(PROLOGUE)];
    let text = if is_utf8 {
        String::from_utf8_lossy(start).into_owned()
    } else {
        Charset::Latin1.decode(start)
    };
    let mut set = None;
    let mut flag = None;
    for line in Lines::new(&text) {
        match lines::words(line).first() {
            Some(&"SET") => set = Some(Charset::named(lines::argument(line)?)?),
            Some(&"FLAG") => flag = Some(line),
            _ => continue,
        }
        if set.is_some() && flag.is_some() {
            break;
        }
    }
    let charset = set.unwrap_or(Charset::Latin1);
    let style = flag.map_or(Ok(Style::default()), |line| Style::of(line, charset))?;
    Ok((charset, style))
}

fn once<T: PartialEq>(directive: &str, first: &T, again: &T) -> Result<(), Error> {
    if first == again {
        return Ok(());
    }
    Err(Error::new(format!(
        "{directive} directive should occur at most once, and in the first 30720 bytes of the *.aff file"
    )))
}

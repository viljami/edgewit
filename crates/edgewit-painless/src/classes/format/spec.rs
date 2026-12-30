//! What stands after a `%` in `String.format`, refused as Java refuses it.

use super::WIDEST;
use crate::fault::{Fault, thrown};

/// The flags, in the order in which Java names them.
const FLAGS: &str = "-#+ 0,(<";

/// `%1$-10.2f`
#[derive(Default)]
pub(super) struct Spec {
    /// The place of its argument from 1 on; 0 for the next one.
    pub place: usize,
    /// Its flags, `<` left out.
    pub flags: String,
    /// Whether it writes the argument of the one before it.
    pub is_same: bool,
    pub width: Option<usize>,
    pub precision: Option<usize>,
    pub letter: char,
}

fn illegal<T>(class: &'static str, why: String) -> Result<T, Fault> {
    Err(thrown(class, why))
}

/// The number at `at`, which moves on behind it.
fn number(of: &str, at: &mut usize, wrong: &'static str) -> Result<Option<usize>, Fault> {
    let digits = &of[*at..];
    let len = digits.bytes().take_while(u8::is_ascii_digit).count();
    if len == 0 {
        return Ok(None);
    }
    *at += len;
    let Ok(number) = digits[..len].parse::<i32>() else {
        return illegal(wrong, i32::MIN.to_string());
    };
    let number = usize::try_from(number).unwrap_or(0);
    if number > WIDEST {
        let why = format!("a value may be {WIDEST} letters wide");
        return illegal("IllegalArgumentException", why);
    }
    Ok(Some(number))
}

/// Reads what stands after a `%`, and gives where it ends.
pub(super) fn read(of: &str) -> Result<(Spec, usize), Fault> {
    let bytes = of.as_bytes();
    let mut spec = Spec::default();
    let mut at = 0;
    let digits = of.bytes().take_while(u8::is_ascii_digit).count();
    if bytes.get(digits) == Some(&b'$')
        && let Some(place) = number(of, &mut at, "IllegalFormatArgumentIndexException")?
    {
        if place == 0 {
            let why = "Illegal format argument index = 0".to_owned();
            return illegal("IllegalFormatArgumentIndexException", why);
        }
        spec.place = place;
        at += 1;
    }
    while let Some(flag) = bytes.get(at).map(|flag| char::from(*flag)) {
        if !FLAGS.contains(flag) {
            break;
        }
        if flag == '<' {
            spec.is_same = true;
        } else if spec.has(flag) {
            return illegal("DuplicateFormatFlagsException", format!("Flags = '{flag}'"));
        } else {
            spec.flags.push(flag);
        }
        at += 1;
    }
    spec.width = number(of, &mut at, "IllegalFormatWidthException")?;
    let mut is_known = true;
    if bytes.get(at) == Some(&b'.') {
        at += 1;
        spec.precision = number(of, &mut at, "IllegalFormatPrecisionException")?;
        is_known = spec.precision.is_some();
    }
    spec.letter = of[at..].chars().next().unwrap_or('\0');
    if !is_known || !"bBhHsScCdoxXeEfgGn%".contains(spec.letter) {
        let first = of.chars().next().unwrap_or('%');
        let why = format!("Conversion = '{first}'");
        return illegal("UnknownFormatConversionException", why);
    }
    spec.check()?;
    Ok((spec, at + 1))
}

impl Spec {
    pub fn has(&self, flag: char) -> bool {
        self.flags.contains(flag)
    }

    /// Refuses the flags in `wrong`, which do not go with what is written.
    pub fn refuse(&self, wrong: &str) -> Result<(), Fault> {
        let Some(flag) = wrong.chars().find(|flag| self.has(*flag)) else {
            return Ok(());
        };
        let kind = self.letter.to_ascii_lowercase();
        let why = format!("Conversion = {kind}, Flags = {flag}");
        illegal("FormatFlagsConversionMismatchException", why)
    }

    fn check(&self) -> Result<(), Fault> {
        match self.letter.to_ascii_lowercase() {
            'n' => {
                self.has_no_precision()?;
                if let Some(width) = self.width {
                    return illegal("IllegalFormatWidthException", width.to_string());
                }
                self.has_flags_of("")
            }
            '%' => {
                self.has_no_precision()?;
                self.has_flags_of("-")?;
                self.has_width_for("-")
            }
            'c' => {
                self.has_no_precision()?;
                self.refuse("#+ 0,(")?;
                self.has_width_for("-")
            }
            kind @ ('b' | 'h' | 's') => {
                self.refuse(if kind == 's' { "" } else { "#" })?;
                self.has_width_for("-")?;
                self.refuse("+ 0,(")
            }
            kind => {
                self.has_width_for("-0")?;
                if self.has('+') && self.has(' ') || self.has('-') && self.has('0') {
                    self.has_flags_of("")?;
                }
                if "dox".contains(kind) {
                    self.has_no_precision()?;
                }
                self.refuse(match kind {
                    'd' | 'g' => "#",
                    'o' | 'x' | 'e' => ",",
                    _ => "",
                })
            }
        }
    }

    fn has_no_precision(&self) -> Result<(), Fault> {
        self.precision.map_or(Ok(()), |precision| {
            illegal("IllegalFormatPrecisionException", precision.to_string())
        })
    }

    /// Refuses flags other than those in `known`.
    fn has_flags_of(&self, known: &str) -> Result<(), Fault> {
        if self.flags.chars().all(|flag| known.contains(flag)) {
            return Ok(());
        }
        let why = format!("Flags = '{}'", self.named());
        illegal("IllegalFormatFlagsException", why)
    }

    /// Refuses a flag of `flags` without a width.
    fn has_width_for(&self, flags: &str) -> Result<(), Fault> {
        if self.width.is_some() || !flags.chars().any(|flag| self.has(flag)) {
            return Ok(());
        }
        illegal("MissingFormatWidthException", self.shown())
    }

    /// As Java names it: its flags stand before its place.
    pub fn shown(&self) -> String {
        let place = match self.place {
            place if place > 0 && !self.is_same => format!("{place}$"),
            _ => String::new(),
        };
        let width = self.width.map(|width| width.to_string());
        let precision = self.precision.map(|precision| format!(".{precision}"));
        let (width, precision) = (width.unwrap_or_default(), precision.unwrap_or_default());
        format!("%{}{place}{width}{precision}{}", self.named(), self.letter)
    }

    fn named(&self) -> String {
        FLAGS
            .chars()
            .filter(|flag| self.has(*flag) || *flag == '<' && self.is_same)
            .collect()
    }
}

//! The letters of a pattern: what so many of one stand for, or why Java refuses them.

use super::{Item, MOST_DIGITS, Number, PatternError, Sign};

/// The letters Java knows and Edgewit does not read: the generic names of a zone and the names of parts of a day.
const UNSUPPORTED_LETTERS: &str = "vB";

/// The field for `width` times `letter`, or Java's refusal.
pub(super) fn field(letter: char, width: usize) -> Result<Item, PatternError> {
    check(letter, width)?;
    let number = |field, least, most, sign| {
        Item::Number(Number {
            field,
            least,
            most,
            sign,
        })
    };
    Ok(match (letter, width) {
        ('y' | 'u' | 'Y', _) => {
            let field = if letter == 'Y' { 'x' } else { letter };
            match width {
                2 => Item::ShortYear(field),
                4.. => number(field, width, MOST_DIGITS, Sign::PastLeast),
                _ => number(field, width, MOST_DIGITS, Sign::Minus),
            }
        }
        ('S', _) => Item::Fraction {
            least: width,
            most: width,
        },
        ('Q' | 'q' | 'M' | 'L' | 'e' | 'c', 1 | 2) => {
            let field = match letter {
                'q' => 'Q',
                'L' => 'M',
                'c' => 'e',
                letter => letter,
            };
            match (field, width) {
                ('e', 1) => number(field, 1, 1, Sign::Never),
                (_, 1) => number(field, 1, MOST_DIGITS, Sign::Minus),
                _ => number(field, 2, 2, Sign::Never),
            }
        }
        // Weekdays have the same names in both.
        ('e' | 'E', _) => Item::Name('E', width),
        ('G' | 'M' | 'L' | 'Q' | 'q' | 'c', _) => Item::Name(letter, width),
        ('a', _) => Item::Half,
        ('Z' | 'X' | 'x' | 'O', _) => Item::Offset(letter, width),
        ('V', _) => Item::ZoneId,
        ('z', _) => Item::ZoneName,
        ('D', 2..) => number(letter, width, 3, Sign::Never),
        ('w', 1) => number(letter, 1, 2, Sign::Never),
        ('W', _) => number(letter, 1, 1, Sign::Never),
        ('A' | 'N' | 'n', _) => number(letter, width, MOST_DIGITS, Sign::Never),
        ('g', _) | (_, 1) => number(letter, width, MOST_DIGITS, Sign::Minus),
        _ => number(letter, width, width, Sign::Never),
    })
}

/// Refuses a letter that is none, one that Java does not take `width` times, and what Edgewit does not read.
fn check(letter: char, width: usize) -> Result<(), PatternError> {
    let most = match letter {
        'y' | 'u' | 'Y' | 'g' | 'A' | 'N' | 'n' if width > MOST_DIGITS => {
            return Err(PatternError::Invalid(format!(
                "The minimum width must be from 1 to 19 inclusive but was {width}"
            )));
        }
        'y' | 'u' | 'Y' | 'g' | 'A' | 'N' | 'n' => MOST_DIGITS,
        'V' if width != 2 => {
            return Err(PatternError::Invalid(format!(
                "Pattern letter count must be 2: {letter}"
            )));
        }
        'd' | 'H' | 'h' | 'k' | 'K' | 'm' | 's' | 'w' | 'V' => 2,
        'a' | 'W' | 'F' => 1,
        'D' => 3,
        'O' if !matches!(width, 1 | 4) => {
            return Err(PatternError::Invalid(format!(
                "Pattern letter count must be 1 or 4: {letter}"
            )));
        }
        'z' | 'O' => 4,
        'S' if width > 9 => {
            return Err(PatternError::Invalid(format!(
                "Minimum width must be from 0 to 9 inclusive but was {width}"
            )));
        }
        'S' => 9,
        'c' if width == 2 => {
            return Err(PatternError::Invalid("Invalid pattern \"cc\"".to_owned()));
        }
        'M' | 'L' | 'Q' | 'q' | 'E' | 'e' | 'c' | 'G' | 'Z' | 'X' | 'x' => 5,
        letter if UNSUPPORTED_LETTERS.contains(letter) => return Err(PatternError::Unsupported),
        letter => {
            return Err(PatternError::Invalid(format!(
                "Unknown pattern letter: {letter}"
            )));
        }
    };
    if width > most {
        return Err(PatternError::Invalid(format!(
            "Too many pattern letters: {letter}"
        )));
    }
    // The long names of zones.
    if (letter, width) == ('z', 4) {
        return Err(PatternError::Unsupported);
    }
    Ok(())
}

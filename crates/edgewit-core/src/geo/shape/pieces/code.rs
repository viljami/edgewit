//! The pieces of a shape as a text, which a column of the index holds: numbers in digits of six bits, each a character
//! below 128, whose seventh bit says that the number goes on.
//!
//! A piece starts with its kind and the sides that are edges. Each corner is then how many places back it came first, or 0
//! and its steps from the last new place.

use std::collections::HashMap;

use super::{Piece, Spot};

pub(super) fn encode(pieces: &[Piece]) -> String {
    let mut out = String::new();
    let mut known: HashMap<Spot, u64> = HashMap::new();
    let mut last = [0_i64; 2];
    for piece in pieces {
        let head = match piece {
            Piece::Point(_) => 0,
            Piece::Segment(_) => 1,
            Piece::Triangle(_, sides) => sides
                .iter()
                .zip([4, 8, 16])
                .fold(2, |head, (side, bit)| if *side { head + bit } else { head }),
        };
        number(head, &mut out);
        for spot in piece.corners() {
            let count = known.len() as u64;
            if let Some(at) = known.get(spot) {
                number(count - at, &mut out);
                continue;
            }
            known.insert(*spot, count);
            number(0, &mut out);
            let here = spot.map(i64::from);
            for (to, from) in here.iter().zip(last) {
                let by = to - from;
                number(by.unsigned_abs() * 2 + u64::from(by < 0), &mut out);
            }
            last = here;
        }
    }
    out
}

fn number(mut rest: u64, out: &mut String) {
    loop {
        let digit = u8::try_from(rest % 64).unwrap_or_default();
        rest /= 64;
        out.push(char::from(if rest == 0 { digit } else { digit | 64 }));
        if rest == 0 {
            return;
        }
    }
}

/// Reads the pieces of a shape; what does not follow the form ends them.
#[must_use]
pub fn decode(code: &str) -> Vec<Piece> {
    let mut reader = Reader {
        bytes: code.bytes(),
        known: Vec::new(),
        last: [0; 2],
    };
    std::iter::from_fn(|| reader.piece()).collect()
}

struct Reader<'a> {
    bytes: std::str::Bytes<'a>,
    known: Vec<Spot>,
    last: [i64; 2],
}

impl Reader<'_> {
    fn number(&mut self) -> Option<u64> {
        let (mut out, mut shift) = (0, 0);
        loop {
            let byte = self.bytes.next()?;
            out |= u64::from(byte & 63).checked_shl(shift)?;
            if byte < 64 {
                return Some(out);
            }
            shift += 6;
        }
    }

    fn corner(&mut self) -> Option<Spot> {
        let back = usize::try_from(self.number()?).ok()?;
        if back > 0 {
            return self.known.get(self.known.len().checked_sub(back)?).copied();
        }
        for axis in 0..2 {
            let by = self.number()?;
            let way = i64::try_from(by / 2).ok()?;
            self.last[axis] += if by % 2 == 0 { way } else { -way };
        }
        let [x, y] = self.last;
        let spot = [i32::try_from(x).ok()?, i32::try_from(y).ok()?];
        self.known.push(spot);
        Some(spot)
    }

    fn piece(&mut self) -> Option<Piece> {
        let head = self.number()?;
        Some(match head % 4 {
            0 => Piece::Point(self.corner()?),
            1 => Piece::Segment([self.corner()?, self.corner()?]),
            _ => Piece::Triangle(
                [self.corner()?, self.corner()?, self.corner()?],
                [4, 8, 16].map(|side| head & side != 0),
            ),
        })
    }
}

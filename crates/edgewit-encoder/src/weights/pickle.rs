//! The part of Python's pickles that `TorchScript` files use. Nothing in them is run: a class is a name, and what it is
//! built from is kept beside it.
//! <https://docs.python.org/3/library/pickletools.html>

use std::{collections::HashMap, rc::Rc};

/// What a pickle holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    None,
    Bool(bool),
    Number(i64),
    Fraction(f64),
    Text(Rc<str>),
    /// The name of a class or a function.
    Global(Rc<str>),
    List(Rc<Vec<Value>>),
    Dict(Rc<Vec<(Value, Value)>>),
    /// What is kept outside of the pickle.
    Outside(Rc<Value>),
    /// What a function makes of its arguments, or a class of its state.
    Made {
        by: Rc<str>,
        of: Rc<Value>,
    },
}

impl Value {
    /// The numbers of a list of sizes.
    #[must_use]
    pub fn sizes(&self) -> Option<Vec<usize>> {
        let Self::List(items) = self else {
            return None;
        };
        items.iter().map(Self::size).collect()
    }

    #[must_use]
    pub fn size(&self) -> Option<usize> {
        match self {
            Self::Number(number) => usize::try_from(*number).ok(),
            _ => None,
        }
    }

    #[must_use]
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(text) | Self::Global(text) => Some(text),
            _ => None,
        }
    }
}

/// How deep values may be in each other. A model has a few parts in each other; more would fill the stack.
const DEEPEST: usize = 200;

/// The bytes, and what has been read.
struct Reader<'a> {
    bytes: &'a [u8],
    /// The values, and how deep each is.
    stack: Vec<(Value, usize)>,
    /// Where the lists that are being written start.
    marks: Vec<usize>,
    memo: HashMap<u32, (Value, usize)>,
}

/// Reads a pickle. Nothing when it is damaged, or has something that `TorchScript` does not write.
#[must_use]
pub fn read(bytes: &[u8]) -> Option<Value> {
    let mut reader = Reader {
        bytes,
        stack: Vec::new(),
        marks: Vec::new(),
        memo: HashMap::new(),
    };
    while let [code] = *reader.take(1)? {
        if code == b'.' {
            return reader.stack.pop().map(|(value, _)| value);
        }
        reader.step(code)?;
    }
    None
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.bytes.split_at_checked(count)?;
        self.bytes = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    fn line(&mut self) -> Option<&'a str> {
        let end = self.bytes.iter().position(|byte| *byte == b'\n')?;
        let line = self.take(end + 1)?;
        std::str::from_utf8(&line[..end]).ok()
    }

    fn text(&mut self, size: usize) -> Option<Value> {
        let text = std::str::from_utf8(self.take(size)?).ok()?;
        Some(Value::Text(text.into()))
    }

    /// What was written since the last mark.
    fn since_mark(&mut self) -> Option<(Vec<Value>, usize)> {
        let start = self.marks.pop()?;
        self.from(start)
    }

    fn last(&mut self, count: usize) -> Option<(Vec<Value>, usize)> {
        self.from(self.stack.len().checked_sub(count)?)
    }

    /// The values from `start` on, and how deep something is that has them in it.
    fn from(&mut self, start: usize) -> Option<(Vec<Value>, usize)> {
        if start > self.stack.len() {
            return None;
        }
        let items = self.stack.split_off(start);
        let deepest = items.iter().map(|(_, depth)| *depth).max().unwrap_or(0);
        let items = items.into_iter().map(|(value, _)| value).collect();
        (deepest < DEEPEST).then_some((items, deepest + 1))
    }

    fn push(&mut self, value: Value) {
        self.stack.push((value, 0));
    }

    fn step(&mut self, code: u8) -> Option<()> {
        match code {
            0x80 => drop(self.take(1)?),
            b'c' => {
                let name = format!("{}.{}", self.line()?, self.line()?);
                self.push(Value::Global(name.into()));
            }
            b'X' => {
                let size = u32::from_le_bytes(self.array()?);
                let text = self.text(size as usize)?;
                self.push(text);
            }
            b'N' => self.push(Value::None),
            0x88 | 0x89 => self.push(Value::Bool(code == 0x88)),
            b'K' | b'M' | b'J' | 0x8a => {
                let number = self.number(code)?;
                self.push(Value::Number(number));
            }
            b'G' => {
                let number = f64::from_be_bytes(self.array()?);
                self.push(Value::Fraction(number));
            }
            b'q' | b'r' | b'h' | b'j' => self.remember(code)?,
            b'(' => self.marks.push(self.stack.len()),
            b')' | b']' => self.push(Value::List(Rc::default())),
            b'}' => self.push(Value::Dict(Rc::default())),
            b't' | 0x85..=0x87 => {
                let (items, depth) = if code == b't' {
                    self.since_mark()?
                } else {
                    self.last(usize::from(code - 0x84))?
                };
                self.stack.push((Value::List(items.into()), depth));
            }
            b'a' | b'e' => {
                let (items, inside) = if code == b'a' {
                    self.last(1)?
                } else {
                    self.since_mark()?
                };
                let (Value::List(list), depth) = self.stack.last_mut()? else {
                    return None;
                };
                *depth = inside.max(*depth);
                Rc::make_mut(list).extend(items);
            }
            b's' | b'u' => {
                let (items, inside) = if code == b's' {
                    self.last(2)?
                } else {
                    self.since_mark()?
                };
                let (Value::Dict(dict), depth) = self.stack.last_mut()? else {
                    return None;
                };
                *depth = inside.max(*depth);
                let (pairs, _) = items.as_chunks::<2>();
                let pairs = pairs
                    .iter()
                    .map(|[key, value]| (key.clone(), value.clone()));
                Rc::make_mut(dict).extend(pairs);
            }
            b'Q' => {
                let (mut id, depth) = self.last(1)?;
                let outside = Value::Outside(id.pop()?.into());
                self.stack.push((outside, depth));
            }
            // A new object, a call, and the state of an object: what makes it, and of what.
            0x81 | b'R' | b'b' => {
                let (mut of, depth) = self.last(1)?;
                let of = of.pop()?.into();
                let (Value::Global(by) | Value::Made { by, .. }, _) = self.stack.pop()? else {
                    return None;
                };
                self.stack.push((Value::Made { by, of }, depth));
            }
            _ => return None,
        }
        Some(())
    }

    fn number(&mut self, code: u8) -> Option<i64> {
        Some(match code {
            b'K' => i64::from(self.take(1)?[0]),
            b'M' => i64::from(u16::from_le_bytes(self.array()?)),
            b'J' => i64::from(i32::from_le_bytes(self.array()?)),
            _ => {
                let size = usize::from(self.take(1)?[0]);
                let bytes = self.take(size)?;
                let is_negative = bytes.last().is_some_and(|byte| *byte >= 0x80);
                let mut whole = [if is_negative { 0xff } else { 0 }; 8];
                whole.get_mut(..size)?.copy_from_slice(bytes);
                i64::from_le_bytes(whole)
            }
        })
    }

    /// Keeps the last value under a number, or gives the one that was kept.
    fn remember(&mut self, code: u8) -> Option<()> {
        let at = if matches!(code, b'q' | b'h') {
            u32::from(self.take(1)?[0])
        } else {
            u32::from_le_bytes(self.array()?)
        };
        if matches!(code, b'q' | b'r') {
            self.memo.insert(at, self.stack.last()?.clone());
        } else {
            let value = self.memo.get(&at)?.clone();
            self.stack.push(value);
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;

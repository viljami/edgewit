//! Reading a template char by char, as the library's parser does.

/// The delimiters a template has where it is read; `{{=<% %>=}}` changes them.
#[derive(Debug, Clone)]
pub(super) struct Delimiters {
    pub open: Vec<char>,
    pub close: Vec<char>,
}

impl Default for Delimiters {
    fn default() -> Self {
        Self {
            open: vec!['{'; 2],
            close: vec!['}'; 2],
        }
    }
}

/// A tag's text and whether its closing delimiter was there.
pub(super) struct Tag {
    pub text: String,
    pub is_closed: bool,
}

/// Where the parser is.
pub(super) struct Reader {
    chars: Vec<char>,
    at: usize,
    pub line: u32,
    /// How many chars of the line were read, by the library's count, which one error names: it leaves some out.
    pub column: usize,
}

impl Reader {
    pub(super) fn new(source: &str) -> Self {
        Self {
            chars: source.chars().collect(),
            at: 0,
            line: 1,
            column: 0,
        }
    }

    pub(super) fn next(&mut self) -> Option<char> {
        let next = self.chars.get(self.at).copied()?;
        self.at += 1;
        self.column += next.len_utf16();
        Some(next)
    }

    /// Goes past `ch` when it is next, without counting it.
    pub(super) fn skip(&mut self, ch: char) -> bool {
        let is_next = self.chars.get(self.at) == Some(&ch);
        self.at += usize::from(is_next);
        is_next
    }

    /// Goes past `ch` when it is next.
    fn take(&mut self, ch: char) -> bool {
        let is_next = self.skip(ch);
        self.column += usize::from(is_next);
        is_next
    }

    /// Goes past the rest of an opening delimiter, whose first char was read.
    pub(super) fn opens(&mut self, delimiters: &Delimiters) -> bool {
        delimiters
            .open
            .get(1)
            .is_none_or(|&second| self.skip(second))
    }

    /// Reads a tag up to its closing delimiter, or to the end of the template. One that starts with `=` first goes on to
    /// the next `=`.
    pub(super) fn tag(&mut self, delimiters: &Delimiters) -> Tag {
        let mut text = String::new();
        let mut is_definition = self.take('=');
        if is_definition {
            text.push('=');
        }
        while let Some(ch) = self.next() {
            if is_definition {
                if ch == '=' {
                    is_definition = false;
                } else {
                    text.push(ch);
                }
                continue;
            }
            if delimiters.close.first() == Some(&ch) {
                if delimiters
                    .close
                    .get(1)
                    .is_none_or(|&second| self.take(second))
                {
                    return Tag {
                        text,
                        is_closed: true,
                    };
                }
                self.column -= 1;
            }
            text.push(ch);
        }
        Tag {
            text,
            is_closed: false,
        }
    }
}

//! Why an expression cannot be read, in the words of Lucene.

/// What is wrong with an expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub why: String,
    /// How many characters stand before it.
    pub at: usize,
    pub cause: Cause,
}

/// What Lucene found it with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// Nothing else.
    None,
    /// The lexer: no word starts so.
    Lexer,
    /// The parser: no expression goes on so.
    Parser,
    /// A number that is too large. OpenSearch says so without a word of the script.
    Number,
}

impl Unread {
    pub(crate) fn new(why: String, at: usize) -> Self {
        Self {
            why,
            at,
            cause: Cause::None,
        }
    }

    /// More in one another than Lucene reads.
    pub(crate) fn deep(source: &str, most: usize, at: usize) -> Self {
        let why = format!("Invalid expression '{source}': Nesting level too deep (>{most})");
        Self::new(why, at)
    }
}

/// `text` between quotes, with its breaks written out.
pub(crate) fn quoted(text: &str) -> String {
    let text = text.replace('\n', "\\n");
    let text = text.replace('\r', "\\r");
    format!("'{}'", text.replace('\t', "\\t"))
}

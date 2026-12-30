//! A script as its parser reads it, before anything is known about types.

/// An expression, and where it starts in the script: a call or a field at its `.`, everything else at its first letter.
#[derive(Debug, Clone, PartialEq)]
pub struct Expr {
    pub at: usize,
    /// How many expressions lie in each other here.
    pub height: usize,
    pub kind: Kind,
}

impl Expr {
    #[must_use]
    pub fn new(at: usize, kind: Kind) -> Self {
        let height = 1 + kind.height();
        Self { at, height, kind }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// A whole number of `radix`, with its suffix.
    Number {
        text: String,
        radix: u32,
    },
    Decimal(String),
    Text(String),
    Bool(bool),
    Null,
    Regex {
        pattern: String,
        flags: String,
    },
    Symbol(String),
    Field {
        of: Box<Expr>,
        name: String,
        is_safe: bool,
    },
    Call {
        of: Box<Expr>,
        name: String,
        given: Vec<Expr>,
        is_safe: bool,
    },
    /// A call of a function of the script.
    Own {
        name: String,
        given: Vec<Expr>,
    },
    Item {
        of: Box<Expr>,
        index: Box<Expr>,
    },
    New {
        class: String,
        given: Vec<Expr>,
    },
    /// `new int[2][3]`, or `new int[] {1, 2}` with its values.
    Array {
        class: String,
        given: Vec<Expr>,
        is_filled: bool,
    },
    List(Vec<Expr>),
    Map(Vec<(Expr, Expr)>),
    /// `!`, `~`, `+` or `-`.
    Unary(Op, Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    InstanceOf(Box<Expr>, String),
    Choice(Box<Expr>, Box<Expr>, Box<Expr>),
    Elvis(Box<Expr>, Box<Expr>),
    Assign {
        to: Box<Expr>,
        /// The operation of `+=` and the like.
        op: Option<Op>,
        value: Box<Expr>,
        /// Whether this is what the target was before, as in `i++`.
        is_before: bool,
    },
    Cast(String, Box<Expr>),
    Lambda(Lambda),
    /// `String::length`, `this::own`, `ArrayList::new`, `int[]::new`.
    Reference {
        of: String,
        name: String,
    },
}

impl Kind {
    /// The greatest height of what is in it.
    fn height(&self) -> usize {
        let all = |of: &[Expr]| of.iter().map(|of| of.height).max().unwrap_or(0);
        match self {
            Self::Field { of, .. }
            | Self::Unary(_, of)
            | Self::InstanceOf(of, _)
            | Self::Cast(_, of) => of.height,
            Self::Call { of, given, .. } => of.height.max(all(given)),
            Self::Own { given, .. } | Self::New { given, .. } | Self::Array { given, .. } => {
                all(given)
            }
            Self::List(items) => all(items),
            Self::Map(pairs) => {
                let heights = pairs
                    .iter()
                    .map(|(key, value)| key.height.max(value.height));
                heights.max().unwrap_or(0)
            }
            Self::Item {
                of: one,
                index: two,
            }
            | Self::Binary(_, one, two)
            | Self::Elvis(one, two)
            | Self::Assign {
                to: one,
                value: two,
                ..
            } => one.height.max(two.height),
            Self::Choice(when, then, other) => when.height.max(then.height).max(other.height),
            Self::Lambda(lambda) => lambda.height,
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Lambda {
    /// The greatest height of the expressions in its body.
    pub height: usize,
    /// The parameters, some with their types.
    pub takes: Vec<(Option<String>, String)>,
    pub body: Block,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Mul,
    Div,
    Rem,
    Add,
    Sub,
    Find,
    Match,
    Left,
    Right,
    Unsigned,
    Less,
    AtMost,
    Greater,
    AtLeast,
    Equal,
    Same,
    NotEqual,
    NotSame,
    BitAnd,
    Xor,
    BitOr,
    And,
    Or,
    Not,
    BitNot,
}

impl Op {
    /// The operator as it is written, and its name in OpenSearch's messages.
    #[must_use]
    pub fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Mul => ("*", "multiplication"),
            Self::Div => ("/", "division"),
            Self::Rem => ("%", "remainder"),
            Self::Add => ("+", "addition"),
            Self::Sub => ("-", "subtraction"),
            Self::Find => ("=~", "find"),
            Self::Match => ("==~", "match"),
            Self::Left => ("<<", "left shift"),
            Self::Right => (">>", "right shift"),
            Self::Unsigned => (">>>", "unsigned shift"),
            Self::Less => ("<", "less than"),
            Self::AtMost => ("<=", "less than or equals"),
            Self::Greater => (">", "greater than"),
            Self::AtLeast => (">=", "greater than or equals"),
            Self::Equal => ("==", "equals"),
            Self::Same => ("===", "reference equals"),
            Self::NotEqual => ("!=", "not equals"),
            Self::NotSame => ("!==", "reference not equals"),
            Self::BitAnd => ("&", "bitwise and"),
            Self::Xor => ("^", "bitwise xor"),
            Self::BitOr => ("|", "boolean or"),
            Self::And => ("&&", "boolean and"),
            Self::Or => ("||", "boolean or"),
            Self::Not => ("!", "boolean not"),
            Self::BitNot => ("~", "bitwise not"),
        }
    }
}

/// Statements in braces; `at` is where they start.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub at: usize,
    pub statements: Vec<Statement>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub at: usize,
    pub kind: Step,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    If {
        when: Expr,
        then: Option<Block>,
        /// `Some(None)` is an `else {}`.
        other: Option<Option<Block>>,
    },
    While(Expr, Option<Block>),
    Do(Option<Block>, Expr),
    For {
        first: Option<Box<Statement>>,
        when: Option<Expr>,
        after: Option<Expr>,
        body: Option<Block>,
    },
    Each {
        class: String,
        name: String,
        of: Expr,
        body: Option<Block>,
    },
    Declare {
        class: String,
        /// Where each name stands, the name, and its value.
        names: Vec<(usize, String, Option<Expr>)>,
    },
    Continue,
    Break,
    Return(Option<Expr>),
    Try {
        body: Option<Block>,
        /// Where each stands, the class, the name, and what to do.
        catches: Vec<(usize, String, String, Option<Block>)>,
    },
    Throw(Expr),
    Expression(Expr),
}

/// `int add(int a, int b) { … }`.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub at: usize,
    pub gives: String,
    pub name: String,
    pub takes: Vec<(String, String)>,
    pub body: Option<Block>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub functions: Vec<Function>,
    pub body: Block,
}

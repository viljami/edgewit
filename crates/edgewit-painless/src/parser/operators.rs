//! How tight each operator between two values binds, and which one a sign is.

use crate::ast::Op;

/// The operator of `sign`, and how tight it binds.
pub(super) fn between(sign: &str) -> Option<(Op, u8)> {
    Some(match sign {
        "*" => (Op::Mul, 13),
        "/" => (Op::Div, 13),
        "%" => (Op::Rem, 13),
        "+" => (Op::Add, 12),
        "-" => (Op::Sub, 12),
        "=~" => (Op::Find, 11),
        "==~" => (Op::Match, 11),
        "<<" => (Op::Left, 10),
        ">>" => (Op::Right, 10),
        ">>>" => (Op::Unsigned, 10),
        "<" => (Op::Less, 9),
        "<=" => (Op::AtMost, 9),
        ">" => (Op::Greater, 9),
        ">=" => (Op::AtLeast, 9),
        "==" => (Op::Equal, 7),
        "===" => (Op::Same, 7),
        "!=" => (Op::NotEqual, 7),
        "!==" => (Op::NotSame, 7),
        "&" => (Op::BitAnd, 6),
        "^" => (Op::Xor, 5),
        "|" => (Op::BitOr, 4),
        "&&" => (Op::And, 3),
        "||" => (Op::Or, 2),
        _ => return None,
    })
}

/// How tight `instanceof` binds.
pub(super) const INSTANCE: u8 = 8;
/// How tight `?:` binds, whose right side is read first.
pub(super) const ELVIS: u8 = 1;

/// The operation of `+=` and the like.
pub(super) fn assigning(sign: &str) -> Option<Op> {
    Some(match sign {
        "*=" => Op::Mul,
        "/=" => Op::Div,
        "%=" => Op::Rem,
        "+=" => Op::Add,
        "-=" => Op::Sub,
        "<<=" => Op::Left,
        ">>=" => Op::Right,
        ">>>=" => Op::Unsigned,
        "&=" => Op::BitAnd,
        "^=" => Op::Xor,
        "|=" => Op::BitOr,
        _ => return None,
    })
}

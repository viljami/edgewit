//! Chinese, Japanese and Korean, after Lucene 10.6's `CJKWidthFilter`, `LowerCaseFilter` and `CJKBigramFilter`: under the
//! Apache licence 2.0, copyright The Apache Software Foundation. Words are not told apart: each pair of neighbouring
//! characters is a token.

use super::{Token, lowercase};
use crate::analysis::tokenizer::{HANGUL, HIRAGANA, IDEOGRAPHIC, KATAKANA};

const PAIR: &str = "<DOUBLE>";
const SINGLE: &str = "<SINGLE>";

/// A character and its byte range in the text.
type Letter = (char, usize, usize);

/// Lower case, with Latin letters and katakana in their usual width.
pub fn normalize(word: &str) -> String {
    lowercase(&usual_width(word))
}

/// `tokens` with each run of characters of these scripts cut into pairs; a character alone stays alone.
pub fn pairs(tokens: Vec<Token>) -> Vec<Token> {
    let mut found = Vec::new();
    let mut run: Vec<Letter> = Vec::new();
    for token in tokens {
        let is_cjk = [HANGUL, HIRAGANA, IDEOGRAPHIC, KATAKANA].contains(&token.kind);
        if !is_cjk || run.last().is_some_and(|(_, _, end)| *end != token.start) {
            cut(&mut run, &mut found);
        }
        if is_cjk {
            run.extend(letters(&token));
        } else {
            found.push(Token {
                text: normalize(&token.text),
                ..token
            });
        }
    }
    cut(&mut run, &mut found);
    for (position, token) in (0..).zip(&mut found) {
        token.position = position;
    }
    found
}

/// The letters of `token`, each at its place, or all at the token's where two became one.
fn letters(token: &Token) -> Vec<Letter> {
    let text: Vec<char> = normalize(&token.text).chars().collect();
    let places: Vec<(usize, usize)> = token
        .text
        .char_indices()
        .map(|(at, c)| (token.start + at, token.start + at + c.len_utf8()))
        .collect();
    let each = text.len() == places.len();
    text.into_iter()
        .enumerate()
        .map(|(at, c)| {
            let (start, end) = if each {
                places[at]
            } else {
                (token.start, token.end)
            };
            (c, start, end)
        })
        .collect()
}

fn cut(run: &mut Vec<Letter>, found: &mut Vec<Token>) {
    if let [(only, start, end)] = run.as_slice() {
        found.push(token(only.to_string(), *start, *end, SINGLE));
    }
    for pair in run.windows(2) {
        if let [(first, start, _), (second, _, end)] = pair {
            found.push(token(
                [*first, *second].iter().collect(),
                *start,
                *end,
                PAIR,
            ));
        }
    }
    run.clear();
}

fn token(text: String, start: usize, end: usize, kind: &'static str) -> Token {
    Token {
        text,
        position: 0,
        start,
        end,
        kind,
    }
}

/// Full width Latin letters and half width katakana as the usual ones; a sound mark joins the katakana before it.
fn usual_width(word: &str) -> String {
    let mut text = String::with_capacity(word.len());
    for c in word.chars() {
        let joined = match (text.chars().last(), c) {
            (Some(before), '\u{FF9E}') => voiced(before),
            (Some(before), '\u{FF9F}') => half_voiced(before),
            _ => None,
        };
        if let Some(joined) = joined {
            text.pop();
            text.push(joined);
        } else {
            text.push(usual(c));
        }
    }
    text
}

fn usual(c: char) -> char {
    /// For U+FF65 to U+FF9F.
    const KATAKANA: &str = "・ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン\u{3099}\u{309A}";
    match c {
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        '\u{FF65}'..='\u{FF9F}' => KATAKANA
            .chars()
            .nth((u32::from(c) - 0xFF65) as usize)
            .unwrap_or(c),
        _ => c,
    }
}

fn voiced(c: char) -> Option<char> {
    Some(match c {
        'ウ' => 'ヴ',
        'カ' => 'ガ',
        'キ' => 'ギ',
        'ク' => 'グ',
        'ケ' => 'ゲ',
        'コ' => 'ゴ',
        'サ' => 'ザ',
        'シ' => 'ジ',
        'ス' => 'ズ',
        'セ' => 'ゼ',
        'ソ' => 'ゾ',
        'タ' => 'ダ',
        'チ' => 'ヂ',
        'ツ' => 'ヅ',
        'テ' => 'デ',
        'ト' => 'ド',
        'ハ' => 'バ',
        'ヒ' => 'ビ',
        'フ' => 'ブ',
        'ヘ' => 'ベ',
        'ホ' => 'ボ',
        'ワ' => 'ヷ',
        'ヰ' => 'ヸ',
        'ヱ' => 'ヹ',
        'ヲ' => 'ヺ',
        'ヽ' => 'ヾ',
        _ => return None,
    })
}

fn half_voiced(c: char) -> Option<char> {
    Some(match c {
        'ハ' => 'パ',
        'ヒ' => 'ピ',
        'フ' => 'プ',
        'ヘ' => 'ペ',
        'ホ' => 'ポ',
        _ => return None,
    })
}

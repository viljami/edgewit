//! Chinese, Japanese and Korean, after Lucene 10.6's `CJKWidthFilter` and `CJKBigramFilter`: under the Apache licence
//! 2.0, copyright The Apache Software Foundation. Words are not told apart: each pair of neighbouring characters is a
//! token.

use crate::{
    analysis::{
        budget::Budget,
        params::Params,
        token::{Token, Tokens},
        tokenizer::{HANGUL, HIRAGANA, IDEOGRAPHIC, KATAKANA},
    },
    error::IndexError,
};

const PAIR: &str = "<DOUBLE>";
const SINGLE: &str = "<SINGLE>";

/// A character and its byte range in the text.
type Letter = (char, usize, usize);

/// `cjk_bigram`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bigrams {
    /// The types of the tokens that it pairs.
    kinds: Vec<&'static str>,
    /// Whether each character is a token too.
    singles: bool,
}

const SCRIPTS: [(&str, &str); 4] = [
    ("han", IDEOGRAPHIC),
    ("hiragana", HIRAGANA),
    ("katakana", KATAKANA),
    ("hangul", HANGUL),
];

impl Bigrams {
    /// Pairs of every script, without the characters.
    pub fn of_all() -> Self {
        let kinds = SCRIPTS.into_iter().map(|(_, kind)| kind).collect();
        Self {
            kinds,
            singles: false,
        }
    }

    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for an `output_unigrams` that is no boolean.
    pub fn define(params: &Params) -> Result<Self, IndexError> {
        let singles = params.flag("output_unigrams", false)?;
        let ignored = params.list("ignored_scripts").unwrap_or_default();
        let kinds = SCRIPTS
            .into_iter()
            .filter(|(script, _)| !ignored.iter().any(|name| name == script))
            .map(|(_, kind)| kind)
            .collect();
        Ok(Self { kinds, singles })
    }

    /// Whether it puts two tokens at one position.
    pub fn stacks(&self) -> bool {
        self.singles
    }
}

/// Cuts each run of characters of these scripts into pairs; a character alone stays alone.
pub fn pairs(tokens: &mut Tokens<'_>, bigrams: &Bigrams) {
    let singles = bigrams.singles;
    let mut found = Vec::new();
    let mut run: Vec<Letter> = Vec::new();
    let trailing = tokens.end - tokens.list.last().map_or(0, |last| last.position + 1);
    let mut next = 0;
    let mut position = 0;
    for token in std::mem::take(&mut tokens.list) {
        let is_cjk = bigrams.kinds.contains(&token.kind);
        if !is_cjk || run.last().is_some_and(|(_, _, end)| *end != token.start) {
            cut(
                &mut run,
                &mut found,
                &mut position,
                singles.then_some(&mut tokens.budget),
            );
        }
        // A word that is missing before this one leaves its gap.
        if !is_cjk {
            position += token.position - next;
        }
        next = token.position + 1;
        if is_cjk {
            run.extend(letters(&token, tokens.text));
        } else {
            found.push(Token { position, ..token });
            position += 1;
        }
    }
    cut(
        &mut run,
        &mut found,
        &mut position,
        singles.then_some(&mut tokens.budget),
    );
    tokens.end = position + trailing;
    tokens.list = found;
    tokens.flat |= singles;
}

/// The letters of `token`, each at its place in `text`, or all at the token's when some are not as they were there.
fn letters(token: &Token, text: &str) -> Vec<Letter> {
    let letters = token.text.chars().count();
    let places: Vec<(usize, usize)> = text[token.start..token.end]
        .char_indices()
        .map(|(at, c)| (token.start + at, token.start + at + c.len_utf8()))
        .collect();
    let each = letters == places.len();
    token
        .text
        .chars()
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

/// With a budget, each letter alone is a token too, and all of them take from it.
fn cut(
    run: &mut Vec<Letter>,
    found: &mut Vec<Token>,
    position: &mut u32,
    mut budget: Option<&mut Budget>,
) {
    let singles = budget.is_some();
    let token = |text, start, end, kind, position| Token {
        text,
        position,
        start,
        end,
        kind,
        length: 1,
        keyword: false,
    };
    let is_alone = run.len() == 1;
    for (at, &(first, start, end)) in run.iter().enumerate() {
        let pair = run.get(at + 1).map(|&(second, _, end)| {
            let text = [first, second].iter().collect();
            token(text, start, end, PAIR, *position)
        });
        if singles || is_alone {
            found.push(token(first.to_string(), start, end, SINGLE, *position));
        } else if pair.is_none() {
            break;
        }
        found.extend(pair.map(|pair| Token {
            length: if singles { 2 } else { 1 },
            ..pair
        }));
        *position += 1;
        let bytes = first.len_utf8();
        if let Some(budget) = &mut budget
            && !(budget.spend(bytes) && budget.spend(bytes * 2))
        {
            break;
        }
    }
    run.clear();
}

/// Full width Latin letters and half width katakana as the usual ones; a sound mark joins the katakana before it.
pub fn usual_width(word: &str) -> String {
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

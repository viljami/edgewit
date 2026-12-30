//! What `i` means without `u` in Java: only the letters from `a` to `z` match in both cases. The crate's `i` knows all
//! letters, so patterns are written out instead: `a[b-d]` is `[aA][b-dB-D]`.

/// `source`, a pattern as the crate reads it, with both cases of its letters; none if
/// the crate has to do that itself.
pub(super) fn both_cases(source: &str) -> Option<String> {
    let mut to = String::with_capacity(source.len() * 2);
    let mut rest = source;
    let mut classes = 0_usize;
    while let Some(letter) = rest.chars().next() {
        let len = match letter {
            '\\' => escape(rest),
            '(' if classes == 0 => head(rest),
            _ => letter.len_utf8(),
        };
        let (now, after) = rest.split_at(len);
        rest = after;
        // What comes again may do so in the other case.
        let is_again = letter == '\\' && now[1..].starts_with(|of| matches!(of, 'k' | '1'..='9'));
        let is_off = letter == '('
            && now
                .split_once('-')
                .is_some_and(|(_, off)| off.contains('i'));
        let is_to_code = classes > 0 && after.starts_with(r"-\");
        if is_again || is_off || is_to_code {
            return None;
        }
        let letter = coded(now)
            .filter(char::is_ascii_alphabetic)
            .unwrap_or(letter);
        match letter {
            '[' if !after.starts_with(':') || classes == 0 => classes += 1,
            ']' => classes = classes.saturating_sub(1),
            _ => {}
        }
        if classes > 0 && letter != '[' {
            let range = after.strip_prefix('-').and_then(|of| of.chars().next());
            if let Some(end) = range.filter(|end| !"[]\\".contains(*end)) {
                rest = &after[1 + end.len_utf8()..];
                to.extend([letter, '-', end]);
                to.push_str(&other_case(letter, end));
                continue;
            }
        }
        if !letter.is_ascii_alphabetic() {
            to.push_str(now);
            continue;
        }
        let (lower, upper) = (letter.to_ascii_lowercase(), letter.to_ascii_uppercase());
        if classes > 0 {
            to.extend([lower, upper]);
        } else {
            to.extend(['[', lower, upper, ']']);
        }
    }
    Some(to)
}

/// The letter that `\x41` and `\u0041` stand for.
fn coded(escape: &str) -> Option<char> {
    let digits = escape.strip_prefix(r"\x").or(escape.strip_prefix(r"\u"))?;
    char::from_u32(u32::from_str_radix(digits.trim_matches(['{', '}']), 16).ok()?)
}

/// How long the escape is that `rest` starts with, such as `\x41`, `\p{L}` or `\k<name>`.
fn escape(rest: &str) -> usize {
    let mut letters = rest.char_indices().skip(1);
    let Some((_, kind)) = letters.next() else {
        return rest.len();
    };
    let after = 1 + kind.len_utf8();
    let of = &rest[after..];
    let end = match (kind, of.chars().next()) {
        ('p' | 'P' | 'x' | 'u', Some('{')) => of.find('}').map(|end| end + 1),
        ('k', Some('<')) => of.find('>').map(|end| end + 1),
        ('p' | 'P', Some(name)) => Some(name.len_utf8()),
        ('x', _) => Some(2),
        ('u', _) => Some(4),
        _ => Some(0),
    };
    let len = after + end.unwrap_or(0);
    if rest.is_char_boundary(len) {
        len
    } else {
        after
    }
}

/// How long the start of a group is: `(`, `(?:`, `(?<=`, `(?<name>` or `(?m-s:`.
fn head(rest: &str) -> usize {
    let Some(of) = rest.strip_prefix("(?") else {
        return 1;
    };
    let is_name = of.starts_with('<') && !of.starts_with("<=") && !of.starts_with("<!");
    let end = if is_name {
        of.find('>').map(|end| end + 1)
    } else {
        of.find(|letter: char| !letter.is_ascii_alphabetic() && letter != '-')
    };
    2 + end.unwrap_or(0)
}

/// The part of a range that the letters from `a` to `z` have in the other case, as a range.
fn other_case(from: char, to: char) -> String {
    let mut other = String::new();
    for (first, last, moved) in [('a', 'z', 'A'), ('A', 'Z', 'a')] {
        let (start, end) = (from.max(first), to.min(last));
        if start <= end {
            let place = |letter: char| u32::from(letter) - u32::from(first) + u32::from(moved);
            let ends = [start, end].map(|letter| char::from_u32(place(letter)));
            if let [Some(start), Some(end)] = ends {
                other = format!("{other}{start}-{end}");
            }
        }
    }
    other
}

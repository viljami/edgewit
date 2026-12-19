//! An expanded grok expression in Oniguruma's Ruby syntax, rewritten for `fancy-regex`: named groups get names Rust
//! accepts (`_g0`, `_g1`, ...), the inline flag `m` (Ruby's "dot matches a line break") becomes `s`, `\h` and `\H`
//! become hexadecimal classes, `\d`, `\w` and `\s` and their negations ASCII classes (Joni's are ASCII, the `regex`
//! crate's Unicode), `\Z` a lookahead, and Ruby's nested quantifier `?*` a `*`.

/// A rewritten expression and the original name of each group it renamed, in order.
#[derive(Debug, PartialEq, Eq)]
pub struct Translated {
    pub regex: String,
    pub names: Vec<(String, String)>,
}

/// The ASCII class each escape stands for in Joni: `(escape, members)`. The upper-case escape is its negation.
const CLASSES: &[(char, &str)] = &[
    ('h', "0-9a-fA-F"),
    ('d', "0-9"),
    ('w', "0-9A-Za-z_"),
    ('s', "\\t\\n\\x0B\\f\\r "),
];

/// `regex` rewritten for `fancy-regex`.
#[must_use]
pub fn translate(regex: &str) -> Translated {
    let chars: Vec<char> = regex.chars().collect();
    let mut out = String::with_capacity(regex.len());
    let mut names = Vec::new();
    // How deep inside character classes the scan is.
    let mut class = 0usize;
    let mut at = 0;
    while at < chars.len() {
        let ch = chars[at];
        match ch {
            '\\' => {
                let next = chars.get(at + 1).copied();
                let ascii = next.and_then(|next| {
                    CLASSES
                        .iter()
                        .find(|(escape, _)| next.to_ascii_lowercase() == *escape)
                        .map(|(_, members)| (next.is_ascii_uppercase(), *members))
                });
                match (next, class, ascii) {
                    (_, 0, Some((negated, members))) => {
                        out.push_str(if negated { "[^" } else { "[" });
                        out.push_str(members);
                        out.push(']');
                    }
                    (_, _, Some((false, members))) => {
                        out.push_str(members);
                        // A `-` after a class escape is a literal one, not the end of a range.
                        if chars.get(at + 2) == Some(&'-') {
                            out.push_str("\\-");
                            at += 1;
                        }
                    }
                    (Some('Z'), 0, _) => out.push_str("(?=\\n?\\z)"),
                    (Some(next), _, _) => {
                        out.push('\\');
                        out.push(next);
                    }
                    (None, _, _) => out.push('\\'),
                }
                at += 2;
                continue;
            }
            '[' if class > 0 && chars.get(at + 1) == Some(&':') => {
                // A POSIX class such as `[:alpha:]`, copied as it is.
                let end = (at + 2..chars.len().saturating_sub(1))
                    .find(|&end| chars[end] == ':' && chars[end + 1] == ']')
                    .map_or(chars.len(), |end| end + 2);
                out.extend(&chars[at..end]);
                at = end;
                continue;
            }
            '[' => {
                class += 1;
                out.push('[');
                at += 1;
                if chars.get(at) == Some(&'^') {
                    out.push('^');
                    at += 1;
                }
                // A `]` first in a class is a literal one.
                if chars.get(at) == Some(&']') {
                    out.push_str("\\]");
                    at += 1;
                }
                continue;
            }
            ']' if class > 0 => class -= 1,
            // Ruby reads `x?*` as `(?:x?)*`, which matches what `x*` does.
            '?' if class == 0 && chars.get(at + 1) == Some(&'*') && !out.ends_with('(') => {
                out.push('*');
                at += 2;
                continue;
            }
            '(' if class == 0 && chars.get(at + 1) == Some(&'?') => {
                if let Some((end, name)) = group_name(&chars, at + 2) {
                    let group = format!("_g{}", names.len());
                    out.push_str("(?P<");
                    out.push_str(&group);
                    out.push('>');
                    names.push((group, name));
                    at = end;
                    continue;
                }
                if let Some(end) = flags(&chars, at + 2) {
                    out.push_str("(?");
                    out.extend(
                        chars[at + 2..end]
                            .iter()
                            .map(|&flag| if flag == 'm' { 's' } else { flag }),
                    );
                    at = end;
                    continue;
                }
            }
            _ => {}
        }
        out.push(ch);
        at += 1;
    }
    Translated { regex: out, names }
}

/// The name of a group `(?<name>` whose `<` is at `at`, and where its pattern starts.
fn group_name(chars: &[char], at: usize) -> Option<(usize, String)> {
    if chars.get(at) != Some(&'<') || matches!(chars.get(at + 1), Some('=' | '!')) {
        return None;
    }
    let close = (at + 1..chars.len()).find(|&end| chars[end] == '>')?;
    Some((close + 1, chars[at + 1..close].iter().collect()))
}

/// Where the inline flags `(?imx-imx` that start at `at` end, before their `)` or `:`.
fn flags(chars: &[char], at: usize) -> Option<usize> {
    let end = (at..chars.len()).find(|&end| !matches!(chars[end], 'i' | 'm' | 'x' | '-'))?;
    (end > at && matches!(chars[end], ')' | ':')).then_some(end)
}

#[cfg(test)]
mod tests;

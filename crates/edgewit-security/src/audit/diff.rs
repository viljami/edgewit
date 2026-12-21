//! The JSON Patch (RFC 6902) a compliance write event shows between a document's old and new source, as the plugin
//! computes it with zjsonpatch's `JsonDiff.asJson`: objects field by field, arrays along their longest common
//! subsequence, a removal and an equal addition turned into a `move`, and an addition of a value the documents share
//! unchanged turned into a `copy`.
//!
//! Documented divergence: when an array has several longest common subsequences with the new one, this may pick
//! another than zjsonpatch (which finds one with Myers' algorithm), and so list other operations for the same change.

use super::json::Json;

/// One step of a JSON Pointer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Key(String),
    Index(usize),
}

impl Token {
    fn text(&self) -> String {
        match self {
            Self::Key(key) => key.clone(),
            Self::Index(index) => index.to_string(),
        }
    }
}

/// A JSON Pointer, by its steps.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Pointer(Vec<Token>);

impl Pointer {
    fn append(&self, token: Token) -> Self {
        let mut tokens = self.0.clone();
        tokens.push(token);
        Self(tokens)
    }

    fn text(&self) -> String {
        let mut text = String::new();
        for token in &self.0 {
            text.push('/');
            text.push_str(&token.text().replace('~', "~0").replace('/', "~1"));
        }
        text
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Add,
    Remove,
    Replace,
    Move,
    Copy,
}

#[derive(Debug, Clone)]
struct Diff {
    op: Op,
    path: Pointer,
    /// The value added, removed or put in place; `None` for a move or a copy.
    value: Option<Json>,
    /// Where a move or a copy goes.
    to: Pointer,
}

impl Diff {
    fn new(op: Op, path: Pointer, value: &Json) -> Self {
        Self {
            op,
            path,
            value: Some(value.clone()),
            to: Pointer::default(),
        }
    }

    fn moved(op: Op, from: Pointer, to: Pointer) -> Self {
        Self {
            op,
            path: from,
            value: None,
            to,
        }
    }
}

/// The patch from `source` to `target` as compact JSON text, or `""` when they are equal. `remove` operations show the
/// removed value only with `removed_values`, as the plugin's diff of a delete does.
#[must_use]
pub fn diff(source: &Json, target: &Json, removed_values: bool) -> String {
    let mut diffs = Vec::new();
    generate(&mut diffs, &Pointer::default(), source, target);
    introduce_moves(&mut diffs);
    introduce_copies(&mut diffs, source, target);
    if diffs.is_empty() {
        return String::new();
    }
    Json::Array(
        diffs
            .iter()
            .map(|diff| render(diff, removed_values))
            .collect(),
    )
    .to_text()
}

fn render(diff: &Diff, removed_values: bool) -> Json {
    let text = |pointer: &Pointer| Json::String(pointer.text());
    let name = match diff.op {
        Op::Add => "add",
        Op::Remove => "remove",
        Op::Replace => "replace",
        Op::Move => "move",
        Op::Copy => "copy",
    };
    let mut fields = vec![("op".to_owned(), Json::from(name))];
    match diff.op {
        Op::Move | Op::Copy => {
            fields.push(("from".to_owned(), text(&diff.path)));
            fields.push(("path".to_owned(), text(&diff.to)));
        }
        Op::Remove => {
            fields.push(("path".to_owned(), text(&diff.path)));
            if removed_values && let Some(value) = &diff.value {
                fields.push(("value".to_owned(), value.clone()));
            }
        }
        Op::Add | Op::Replace => {
            fields.push(("path".to_owned(), text(&diff.path)));
            fields.push(("value".to_owned(), diff.value.clone().unwrap_or(Json::Null)));
        }
    }
    Json::Object(fields)
}

fn generate(diffs: &mut Vec<Diff>, path: &Pointer, source: &Json, target: &Json) {
    if source == target {
        return;
    }
    match (source, target) {
        (Json::Array(from), Json::Array(to)) => compare_arrays(diffs, path, from, to),
        (Json::Object(from), Json::Object(_)) => {
            for (key, value) in from {
                let at = path.append(Token::Key(key.clone()));
                match target.get(key) {
                    Some(new) => generate(diffs, &at, value, new),
                    None => diffs.push(Diff::new(Op::Remove, at, value)),
                }
            }
            if let Json::Object(to) = target {
                for (key, value) in to {
                    if source.get(key).is_none() {
                        diffs.push(Diff::new(
                            Op::Add,
                            path.append(Token::Key(key.clone())),
                            value,
                        ));
                    }
                }
            }
        }
        _ => diffs.push(Diff::new(Op::Replace, path.clone(), target)),
    }
}

fn compare_arrays(diffs: &mut Vec<Diff>, path: &Pointer, source: &[Json], target: &[Json]) {
    let lcs = longest_common_subsequence(source, target);
    let (mut src, mut tgt, mut pos) = (0, 0, 0);
    for &common in &lcs {
        loop {
            let (from, to) = (&source[src], &target[tgt]);
            if common == from && common == to {
                src += 1;
                tgt += 1;
                pos += 1;
                break;
            }
            if common == from {
                diffs.push(Diff::new(Op::Add, path.append(Token::Index(pos)), to));
                pos += 1;
                tgt += 1;
            } else if common == to {
                diffs.push(Diff::new(Op::Remove, path.append(Token::Index(pos)), from));
                src += 1;
            } else {
                generate(diffs, &path.append(Token::Index(pos)), from, to);
                src += 1;
                tgt += 1;
                pos += 1;
            }
        }
    }
    while src < source.len() && tgt < target.len() {
        generate(
            diffs,
            &path.append(Token::Index(pos)),
            &source[src],
            &target[tgt],
        );
        src += 1;
        tgt += 1;
        pos += 1;
    }
    for value in &target[tgt..] {
        diffs.push(Diff::new(Op::Add, path.append(Token::Index(pos)), value));
        pos += 1;
    }
    for value in &source[src..] {
        diffs.push(Diff::new(Op::Remove, path.append(Token::Index(pos)), value));
    }
}

/// A longest common subsequence of `a` and `b`.
fn longest_common_subsequence<'a>(a: &'a [Json], b: &[Json]) -> Vec<&'a Json> {
    let mut lengths = vec![vec![0_usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lengths[i][j] = if a[i] == b[j] {
                lengths[i + 1][j + 1] + 1
            } else {
                lengths[i + 1][j].max(lengths[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut common) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            common.push(&a[i]);
            i += 1;
            j += 1;
        } else if lengths[i + 1][j] >= lengths[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    common
}

/// zjsonpatch's `introduceMoveOperation`: a removal and a later equal addition (or the other way round) become one
/// move.
fn introduce_moves(diffs: &mut Vec<Diff>) {
    let mut i = 0;
    while i < diffs.len() {
        let first = diffs[i].clone();
        if matches!(first.op, Op::Add | Op::Remove) {
            for j in i + 1..diffs.len() {
                if diffs[j].value != first.value {
                    continue;
                }
                let moved = match (first.op, diffs[j].op) {
                    (Op::Remove, Op::Add) => {
                        let to = relative_path(&diffs[j].path, &diffs[i + 1..j]);
                        Some(Diff::moved(Op::Move, first.path.clone(), to))
                    }
                    (Op::Add, Op::Remove) => {
                        let from = relative_path(&diffs[j].path, &diffs[i..j]);
                        Some(Diff::moved(Op::Move, from, first.path.clone()))
                    }
                    _ => None,
                };
                if let Some(moved) = moved {
                    diffs.remove(j);
                    diffs[i] = moved;
                    break;
                }
            }
        }
        i += 1;
    }
}

/// `path` as it is before the additions and removals of `between` ran (`computeRelativePath`).
fn relative_path(path: &Pointer, between: &[Diff]) -> Pointer {
    let mut counters = vec![0_i64; path.0.len()];
    for diff in between
        .iter()
        .filter(|diff| matches!(diff.op, Op::Add | Op::Remove))
    {
        let steps = &diff.path.0;
        let Some(last) = steps.last() else { continue };
        let parent_matches = steps.len() <= path.0.len()
            && steps[..steps.len() - 1]
                .iter()
                .zip(&path.0)
                .all(|(a, b)| a.text() == b.text());
        if parent_matches && matches!(last, Token::Index(_)) {
            counters[steps.len() - 1] += if diff.op == Op::Add { -1 } else { 1 };
        }
    }
    let tokens = path
        .0
        .iter()
        .zip(counters)
        .map(|(token, counter)| match token {
            Token::Index(index) if counter != 0 => Token::Index(
                usize::try_from(i64::try_from(*index).unwrap_or(i64::MAX) + counter).unwrap_or(0),
            ),
            other => other.clone(),
        })
        .collect();
    Pointer(tokens)
}

/// zjsonpatch's `introduceCopyOperation`: an addition of a value found unchanged in both documents becomes a copy of it.
fn introduce_copies(diffs: &mut [Diff], source: &Json, target: &Json) {
    let mut unchanged = Vec::new();
    collect_unchanged(&mut unchanged, &Pointer::default(), source, target);
    for diff in diffs.iter_mut().filter(|diff| diff.op == Op::Add) {
        let Some(value) = &diff.value else { continue };
        let found = unchanged
            .iter()
            .find(|(same, _)| *same == value)
            .map(|(_, at)| at);
        if let Some(from) = found.filter(|from| is_allowed(from, &diff.path)) {
            *diff = Diff::moved(Op::Copy, (*from).clone(), diff.path.clone());
        }
    }
}

/// The values both documents hold unchanged, each with the first place it was found (`computeUnchangedValues`).
fn collect_unchanged<'a>(
    found: &mut Vec<(&'a Json, Pointer)>,
    path: &Pointer,
    source: &Json,
    target: &'a Json,
) {
    if source == target {
        if !found.iter().any(|(value, _)| *value == target) {
            found.push((target, path.clone()));
        }
        return;
    }
    match (source, target) {
        (Json::Object(from), Json::Object(_)) => {
            for (key, value) in from {
                if let Some(new) = target.get(key) {
                    collect_unchanged(found, &path.append(Token::Key(key.clone())), value, new);
                }
            }
        }
        (Json::Array(from), Json::Array(to)) => {
            for (index, (old, new)) in from.iter().zip(to).enumerate() {
                collect_unchanged(found, &path.append(Token::Index(index)), old, new);
            }
        }
        _ => {}
    }
}

/// `isAllowed`: a copy may not come from the place it goes to, nor from a later array position than it.
fn is_allowed(source: &Pointer, destination: &Pointer) -> bool {
    let numeric = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let later = source.0.iter().zip(&destination.0).any(|(from, to)| {
        let (from, to) = (from.text(), to.text());
        numeric(&from) && numeric(&to) && from > to
    });
    !later && source != destination
}

#[cfg(test)]
mod tests;

//! How the script of a sparse model makes weights of a text's numbers: it takes the logarithm once or twice, and may drop
//! the small ones.
//! <https://github.com/opensearch-project/opensearch-py-ml/blob/main/opensearch_py_ml/ml_models/sparse_encoding_model.py>

/// What is said of the weights that stay.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Least {
    /// All do.
    None,
    /// Those above this share of the largest one.
    Share(f32),
    /// The same, by the constant with this number, which is in a file of its own.
    Constant(usize),
    /// In a way that Edgewit does not know.
    Other,
}

/// How often `code` takes the logarithm, and which weights stay. Nothing for code that makes no weights.
#[must_use]
pub fn read(code: &str) -> Option<(usize, Least)> {
    let logs = code.matches("torch.log(").count() + code.matches("torch.log1p(").count();
    if logs == 0 || !code.contains("torch.relu(") {
        return None;
    }
    let least = if code.contains("torch.gt(") {
        let factors = code.split("torch.mul(").skip(1).filter_map(last_argument);
        factors.filter_map(factor).last().unwrap_or(Least::Other)
    } else {
        Least::None
    };
    Some((logs, least))
}

/// The last argument of the call that `rest` starts in.
fn last_argument(rest: &str) -> Option<&str> {
    let mut depth = 0;
    let mut start = 0;
    for (at, char) in rest.char_indices() {
        match char {
            '(' | '[' => depth += 1,
            ')' if depth == 0 => return Some(rest[start..at].trim()),
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => start = at + 1,
            _ => {}
        }
    }
    None
}

fn factor(argument: &str) -> Option<Least> {
    if let Some(number) = argument.strip_prefix("CONSTANTS.c") {
        return number.parse().ok().map(Least::Constant);
    }
    argument.parse().ok().map(Least::Share)
}

#[cfg(test)]
mod tests;

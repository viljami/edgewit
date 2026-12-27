//! Picks queries that people searched for a query set.

/// Picks `size` of `queries`, which come with how often they were searched. The more often, the more likely, and none twice.
/// `random` gives numbers from 0 to below the one that it gets.
#[must_use]
pub fn weighted(
    mut queries: Vec<(String, u64)>,
    size: usize,
    mut random: impl FnMut(u64) -> u64,
) -> Vec<String> {
    let mut total: u64 = queries.iter().map(|(_, count)| count).sum();
    let mut picked = Vec::new();
    while picked.len() < size && total > 0 {
        let mut at = random(total);
        let found = queries.iter().position(|(_, count)| {
            let is_here = at < *count;
            at = at.saturating_sub(*count);
            is_here
        });
        let Some(found) = found else {
            break;
        };
        let (query, count) = queries.swap_remove(found);
        total -= count;
        picked.push(query);
    }
    picked
}

/// The `size` of `queries` that were searched most often.
#[must_use]
pub fn top(mut queries: Vec<(String, u64)>, size: usize) -> Vec<String> {
    queries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    queries.truncate(size);
    queries.into_iter().map(|(query, _)| query).collect()
}

#[cfg(test)]
mod tests;

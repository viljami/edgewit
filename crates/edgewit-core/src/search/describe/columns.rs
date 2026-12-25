//! The order in which Lucene lists the numbers that a query looks for in doc values.

use num_traits::AsPrimitive;

/// `sorted`, whole numbers in ascending order, as Lucene's `LongHashSet` hands them out: by the slot of their hash in a
/// table of a power of two, more than one and a half times their count, or the next slot that is free.
pub(super) fn in_table(sorted: Vec<String>) -> Vec<String> {
    let size = (sorted.len() * 3 / 2 + 1).next_power_of_two();
    let mut table: Vec<Option<String>> = vec![None; size];
    for number in sorted {
        let mut slot = hash(&number) & (size - 1);
        while table[slot].is_some() {
            slot = (slot + 1) & (size - 1);
        }
        table[slot] = Some(number);
    }
    table.into_iter().flatten().collect()
}

/// Java's `Long.hashCode` of the 64 bits of `number`, which may be unsigned.
fn hash(number: &str) -> usize {
    let bits: u64 = number.parse::<i128>().unwrap_or_default().as_();
    let folded: u32 = (bits ^ (bits >> 32)).as_();
    folded.as_()
}

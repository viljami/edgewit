use super::*;

fn of(keys: &[(i32, char)]) -> Heap<i32, char> {
    let mut heap = Heap::default();
    for (key, value) in keys {
        heap.add(*key, *value);
    }
    heap
}

#[test]
fn the_smallest_comes_first() {
    let heap = of(&[(3, 'a'), (1, 'b'), (2, 'c'), (0, 'd')]);

    assert_eq!(heap.entries(), [(0, 'd'), (1, 'b'), (2, 'c'), (3, 'a')]);
    assert_eq!(heap.first(), Some(&(0, 'd')));
}

#[test]
fn equal_entries_stay_where_they_were_added() {
    let heap = of(&[(1, 'a'), (1, 'b'), (1, 'c')]);

    assert_eq!(heap.entries(), [(1, 'a'), (1, 'b'), (1, 'c')]);
}

#[test]
fn a_replaced_first_goes_down_the_side_of_the_smaller() {
    let mut heap = of(&[(1, 'a'), (3, 'b'), (2, 'c'), (4, 'd'), (5, 'e')]);

    heap.replace_first((6, 'f'));

    assert_eq!(
        heap.entries(),
        [(2, 'c'), (3, 'b'), (6, 'f'), (4, 'd'), (5, 'e')]
    );
}

#[test]
fn of_two_equal_ones_the_left_goes_up() {
    let mut heap = of(&[(1, 'a'), (2, 'b'), (2, 'c')]);

    heap.replace_first((3, 'd'));

    assert_eq!(heap.entries(), [(2, 'b'), (3, 'd'), (2, 'c')]);
}

#[test]
fn an_equal_first_stays() {
    let mut heap = of(&[(1, 'a'), (2, 'b')]);

    heap.replace_first((2, 'c'));

    assert_eq!(heap.entries(), [(2, 'c'), (2, 'b')]);
}

#[test]
fn an_empty_one_has_nothing_to_replace() {
    let mut heap: Heap<i32, char> = Heap::default();

    heap.replace_first((1, 'a'));

    assert_eq!(heap.first(), None);
}

#[test]
fn entries_are_taken_out_from_the_smallest_on() {
    let mut heap = of(&[(3, 'a'), (1, 'b'), (1, 'c'), (2, 'd')]);

    let taken: Vec<_> = std::iter::from_fn(|| heap.pop()).collect();

    // The last entry goes to the front, so of equal ones another may come first than was added first.
    assert_eq!(taken, [(1, 'b'), (1, 'c'), (2, 'd'), (3, 'a')]);
}

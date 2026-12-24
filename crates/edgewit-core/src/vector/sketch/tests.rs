//! What a sketch holds, and how near to the truth it tells.

use num_traits::AsPrimitive;
use rstest::rstest;

use super::{Sketched, pack, words};
use crate::vector::space::{Probe, Space, square};

#[test]
fn a_sketch_has_the_signs_from_the_lowest_bit() {
    let mut vector = vec![0.0_f32; 66];
    vector[1] = -3.0;
    vector[63] = 1.0;
    vector[65] = -4.0;

    let sketch = pack(&vector);

    // The square of the length is 26, and the numbers without signs add up to 8.
    let first = u64::from(3.25_f32.to_bits()) << 32 | u64::from(26.0_f32.to_bits());
    assert_eq!(sketch, [first, 0b10, 0b10]);
    assert_eq!(words(66), 3);
    assert_eq!(words(64), 2);
}

#[test]
fn a_vector_without_length_has_a_sketch() {
    assert_eq!(pack(&[0.0, 0.0]), [0, 0]);
}

/// A sketch has all there is of a vector whose numbers differ in their signs alone.
#[rstest]
fn of_numbers_of_one_size_the_distance_is_exact(
    #[values(Space::L2, Space::InnerProduct, Space::Cosine)] space: Space,
    #[values(1, 8, 13, 64, 71, 200)] length: usize,
) {
    let query: Vec<f32> = (0..length)
        .map(|at| {
            let number: f32 = (at * 7 % 11).as_();
            number - 4.5
        })
        .collect();
    let stored: Vec<f32> = (0..length)
        .map(|at| if at % 3 == 0 { -0.5 } else { 0.5 })
        .collect();
    let probe = Probe::new(space, query.clone());

    let about = Sketched::new(&probe).distance(&pack(&stored));

    // Of the cosine, the order alone is told: 1 is not added, nor is the length of the query taken off.
    let exact = match space {
        Space::Cosine => (probe.distance(&stored) - 1.0) * square(&query).sqrt(),
        _ => probe.distance(&stored),
    };
    assert!(
        (about - exact).abs() <= exact.abs() * 1e-5,
        "{about} {exact}"
    );
}

//! Numbers by their names.

use ndarray::array;
use rstest::{fixture, rstest};

use super::*;

#[fixture]
fn weights() -> Weights {
    let tensor = |is_by_input| Tensor {
        shape: vec![2, 3],
        data: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        is_by_input,
    };
    let mut weights = Weights::default();
    weights.put("by input".to_owned(), tensor(true));
    weights.put("by output".to_owned(), tensor(false));
    weights
}

#[rstest]
fn a_matrix_has_a_row_for_each_number_that_goes_in(mut weights: Weights) {
    let by_input = weights.matrix("by input").unwrap();
    assert_eq!(by_input, array![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
    let by_output = weights.matrix("by output").unwrap();
    assert_eq!(by_output, array![[1.0, 4.0], [2.0, 5.0], [3.0, 6.0]]);
}

#[rstest]
fn a_table_is_as_it_was_written_and_goes_out_of_hand(mut weights: Weights) {
    let table = weights.table("by output").unwrap();
    assert_eq!(table, array![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0]]);
    let gone = weights.table("by output").unwrap_err().to_string();
    assert_eq!(gone, "The model cannot be used: it has no [by output]");
    let other = weights.vector("by input").unwrap_err().to_string();
    assert_eq!(
        other,
        "The model cannot be used: [by input] has the shape [2, 3]"
    );
}

#[test]
fn the_shortest_name_is_that_of_the_transformer() {
    let mut weights = Weights::default();
    assert_eq!(weights.prefix(), None);
    for name in [
        "head.bert.embeddings.word_embeddings.weight",
        "bert.embeddings.word_embeddings.weight",
        "x",
    ] {
        weights.put(name.to_owned(), Tensor::default());
    }
    assert_eq!(weights.prefix().as_deref(), Some("bert."));
}

#[test]
fn a_budget_counts_down_and_does_not_overflow() {
    let mut budget = Budget::new(100);
    assert_eq!(budget.take(&[5, 4]).unwrap(), 20);
    assert_eq!(budget.used(), 80);
    assert!(matches!(
        budget.take(&[6]),
        Err(Error::Memory { most: 100 })
    ));
    assert!(budget.take(&[usize::MAX, 2]).is_err());
    assert!(budget.take(&[usize::MAX]).is_err());
    assert_eq!(budget.take(&[5]).unwrap(), 5);
    assert_eq!(budget.used(), 100);
}

#[test]
fn many_numbers_are_read_in_parts() {
    let numbers: Vec<f32> = (0..10_000_u16).map(f32::from).collect();
    let bytes: Vec<u8> = numbers.iter().flat_map(|x| x.to_le_bytes()).collect();
    assert_eq!(
        floats(&mut bytes.as_slice(), numbers.len()).unwrap(),
        numbers
    );
    assert!(floats(&mut bytes.as_slice(), numbers.len() + 1).is_err());
    assert_eq!(floats(&mut &bytes[..4], 1).unwrap(), numbers[..1]);
}

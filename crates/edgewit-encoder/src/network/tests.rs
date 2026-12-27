//! What a network refuses, and the table for distances. `crate::tests` has what networks answer.

use ndarray::array;
use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    package,
    tests::unpacked,
    weights::{Budget, Tensor},
};

const PLENTY: usize = 1 << 20;

fn weights(archive: &str) -> Weights {
    Weights::read(
        &package::model_in(unpacked(archive).path()),
        &mut Budget::new(PLENTY),
    )
    .unwrap()
}

fn numbers(shape: &[usize]) -> Tensor {
    let data = vec![1.0; shape.iter().product()];
    Tensor {
        shape: shape.to_vec(),
        data,
        is_by_input: true,
    }
}

fn refused(weights: &mut Weights, config: &Config) -> String {
    Network::read(weights, "", config).unwrap_err().to_string()
}

const UNFIT: &str = "The model cannot be used: the sizes of its parts do not fit together";

#[rstest]
#[case::places("bert", "embeddings.position_embeddings.weight", &[20, 7], UNFIT)]
#[case::no_places("bert", "embeddings.position_embeddings.weight", &[0, 8], UNFIT)]
#[case::only_the_first_places("roberta", "embeddings.position_embeddings.weight", &[2, 8], UNFIT)]
#[case::kinds("bert", "embeddings.token_type_embeddings.weight", &[2, 7], UNFIT)]
#[case::norm("bert", "embeddings.LayerNorm.weight", &[7], UNFIT)]
#[case::norm_bias("bert", "embeddings.LayerNorm.bias", &[7], UNFIT)]
#[case::key("bert", "encoder.layer.1.attention.self.key.weight", &[7, 8], UNFIT)]
#[case::up("bert", "encoder.layer.1.intermediate.dense.weight", &[7, 12], UNFIT)]
#[case::down("bert", "encoder.layer.1.output.dense.weight", &[11, 8], UNFIT)]
#[case::first_norm("bert", "encoder.layer.1.attention.output.LayerNorm.bias", &[7], UNFIT)]
#[case::first_norm_weight("bert", "encoder.layer.1.attention.output.LayerNorm.weight", &[7], UNFIT)]
#[case::second_norm("bert", "encoder.layer.1.output.LayerNorm.weight", &[7], UNFIT)]
#[case::distances("mpnet", "encoder.relative_attention_bias.weight", &[3, 2], UNFIT)]
#[case::widening("albert", "encoder.embedding_hidden_mapping_in.weight", &[5, 8], UNFIT)]
#[case::bias(
    "bert", "encoder.layer.0.attention.self.query.weight", &[8, 7],
    "The model cannot be used: the sizes in [encoder.layer.0.attention.self.query] differ"
)]
#[case::shape(
    "bert", "embeddings.word_embeddings.weight", &[8],
    "The model cannot be used: [embeddings.word_embeddings.weight] has the shape [8]"
)]
fn parts_that_do_not_fit_are_refused(
    #[case] kind: &str,
    #[case] part: &str,
    #[case] shape: &[usize],
    #[case] reason: &str,
) {
    let mut weights = weights(&format!("{kind}-onnx.zip"));
    assert!(weights.has(part));
    weights.put(part.to_owned(), numbers(shape));
    assert_eq!(refused(&mut weights, &Config::default()), reason);
}

#[test]
fn other_kinds_of_models_are_refused() {
    let reason = "The model cannot be used: Edgewit runs BERT, RoBERTa, DistilBERT, MPNet, ALBERT and ELECTRA";
    assert_eq!(refused(&mut Weights::default(), &Config::default()), reason);
}

#[test]
fn endless_layers_are_refused() {
    let layers = |count| Config {
        layers: Some(count),
        ..Config::default()
    };
    assert_eq!(
        refused(&mut weights("albert-onnx.zip"), &layers(129)),
        UNFIT
    );
    assert!(Network::read(&mut weights("albert-onnx.zip"), "", &layers(128)).is_ok());
}

#[test]
fn a_model_may_have_no_kinds_of_texts() {
    let mut weights = weights("bert-onnx.zip");
    let kinds = "embeddings.token_type_embeddings.weight";
    weights.put(kinds.to_owned(), numbers(&[0, 8]));
    let network = Network::read(&mut weights, "", &Config::default()).unwrap();
    assert!(network.kinds.is_none());
}

#[test]
fn vectors_without_numbers_have_no_heads() {
    let config = Config {
        heads: Some(0),
        ..Config::default()
    };
    assert!(heads(&Weights::default(), &config, None, 0).is_err());
}

#[rstest]
#[case::of_the_code(&[(8, 1), (3, 3), (0, 8), (2, 4)], None, Some(2))]
#[case::of_the_configuration(&[(3, 3)], Some(4), Some(4))]
#[case::unknown(&[], None, None)]
#[case::none(&[], Some(0), None)]
#[case::uneven(&[], Some(3), None)]
fn the_heads_come_from_the_code_or_the_configuration(
    #[case] pairs: &[(usize, usize)],
    #[case] configured: Option<usize>,
    #[case] expected: Option<usize>,
) {
    let mut weights = Weights::default();
    weights.pairs.extend(pairs);
    let config = Config {
        heads: configured,
        ..Config::default()
    };
    let found = heads(&weights, &config, None, 8);
    if expected.is_none() {
        let reason = found.as_ref().unwrap_err().to_string();
        assert!(
            reason.ends_with("put [num_attention_heads] into [all_config]"),
            "{reason}"
        );
    }
    assert_eq!(found.ok(), expected);
}

/// Values of `MPNetEncoder.relative_position_bucket` in `transformers`.
#[rstest]
#[case::same(0, 0)]
#[case::next(1, 1)]
#[case::last_with_its_own(7, 7)]
#[case::first_range(8, 8)]
#[case::ranges_grow(12, 9)]
#[case::far(40, 12)]
#[case::farther(91, 15)]
#[case::farthest(500, 15)]
fn far_pieces_share_a_row(#[case] distance: usize, #[case] row: usize) {
    assert_eq!(bucket(distance, 0, 32), row);
    let ahead = if distance == 0 { 0 } else { 16 + row };
    assert_eq!(bucket(0, distance, 32), ahead);
}

#[test]
fn a_model_says_how_much_it_takes() {
    let config = Config::read(&json!({})).unwrap();
    let bert = Network::read(&mut weights("bert-onnx.zip"), "", &config).unwrap();
    assert_eq!((bert.width(), bert.most()), (8, 20));
    assert!(bert.takes(&[30; 20]));
    for other in [&[31][..], &[0; 21], &[]] {
        assert!(!bert.takes(other), "{other:?}");
    }
    let roberta = Network::read(&mut weights("roberta-onnx.zip"), "", &config).unwrap();
    assert_eq!(roberta.most(), 20);
}

#[test]
fn a_scale_is_the_same_for_every_vector() {
    let norm = Norm {
        weight: array![1.0, 2.0],
        bias: array![0.0, 1.0],
        epsilon: 0.0,
    };
    let mut vectors = array![[1.0, 3.0], [500.0, 100.0]];
    norm.apply(&mut vectors);
    assert!(
        (&vectors - &array![[-1.0, 3.0], [1.0, -1.0]])
            .iter()
            .all(|x| x.abs() < 1e-6),
        "{vectors}"
    );
}

#[rstest]
#[case::as_wide_as_both(4, 3, true)]
#[case::too_many_numbers_come_in(5, 3, false)]
#[case::the_next_takes_others(4, 2, false)]
fn a_layer_joins_what_is_as_wide(#[case] width: usize, #[case] next: usize, #[case] joins: bool) {
    let layer = |inputs: usize, outputs: usize| Linear {
        weight: Array2::zeros((inputs, outputs)),
        bias: Array1::zeros(outputs),
    };
    assert_eq!(layer(4, 3).joins(width, &layer(next, 1)), joins);
}

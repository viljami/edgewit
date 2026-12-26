//! What a registration says about a model.

use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::nothing(json!({}), Pooling::Mean)]
#[case::mean(json!({"pooling_mode": "MEAN"}), Pooling::Mean)]
#[case::root(json!({"pooling_mode": "MEAN_SQRT_LEN"}), Pooling::MeanSqrtLen)]
#[case::max(json!({"pooling_mode": "max"}), Pooling::Max)]
#[case::weighted(json!({"pooling_mode": "WEIGHTED_MEAN"}), Pooling::WeightedMean)]
#[case::first(json!({"pooling_mode": "cls"}), Pooling::Cls)]
#[case::last(json!({"pooling_mode": "LAST_TOKEN"}), Pooling::LastToken)]
fn the_pooling_has_the_names_of_opensearch(#[case] config: Value, #[case] pooling: Pooling) {
    assert_eq!(Config::read(&config).unwrap().pooling, pooling);
}

#[test]
fn an_unknown_pooling_is_refused() {
    let refused = Config::read(&json!({"pooling_mode": "none"})).unwrap_err();
    let reason = "The model cannot be used: [pooling_mode] NONE is not supported by Edgewit";
    assert_eq!(refused.to_string(), reason);
}

#[rstest]
#[case::bert(
    r#"{"num_attention_heads": 12, "num_hidden_layers": 6, "layer_norm_eps": 1e-05, "hidden_act": "gelu"}"#,
    Config { heads: Some(12), layers: Some(6), epsilon: Some(1e-5), activation: Some(Activation::Gelu), ..Config::default() }
)]
#[case::distilbert(
    r#"{"n_heads": 4, "n_layers": 3, "activation": "relu"}"#,
    Config { heads: Some(4), layers: Some(3), activation: Some(Activation::Relu), ..Config::default() }
)]
#[case::new_gelu(
    r#"{"hidden_act": "gelu_new"}"#,
    Config { activation: Some(Activation::GeluTanh), ..Config::default() }
)]
#[case::gelu_by_another_name(
    r#"{"hidden_act": "gelu_pytorch_tanh"}"#,
    Config { activation: Some(Activation::GeluTanh), ..Config::default() }
)]
#[case::unknown_curve(r#"{"hidden_act": "swish"}"#, Config::default())]
#[case::damaged("{", Config::default())]
fn the_models_own_configuration_is_read(#[case] all: &str, #[case] expected: Config) {
    assert_eq!(Config::read(&json!({"all_config": all})).unwrap(), expected);
}

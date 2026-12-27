//! Small graphs, written by hand. `crate::tests` reads those that `PyTorch` writes.

use std::io::{Seek, SeekFrom, Write};

use rstest::rstest;

use super::*;

/// A field with bytes, all shorter than 128 or with their size in two bytes.
fn field(number: u8, bytes: &[u8]) -> Vec<u8> {
    let size = u16::try_from(bytes.len()).unwrap();
    let [low, high] = [size & 0x7f, size >> 7].map(|part| u8::try_from(part).unwrap());
    [&[number << 3 | 2, low | 0x80, high], bytes].concat()
}

fn tensor(name: &str, kind: u8, shape: &[u8], rest: &[u8]) -> Vec<u8> {
    let shape: Vec<u8> = shape.iter().flat_map(|size| [0x08, *size]).collect();
    [
        shape,
        vec![0x10, kind],
        field(8, name.as_bytes()),
        rest.to_vec(),
    ]
    .concat()
}

fn fractions(name: &str, shape: &[u8], numbers: &[f32]) -> Vec<u8> {
    let bytes: Vec<u8> = numbers.iter().flat_map(|x| x.to_le_bytes()).collect();
    field(5, &tensor(name, 1, shape, &field(9, &bytes)))
}

fn whole(name: &str, number: i64) -> Vec<u8> {
    field(5, &tensor(name, 7, &[1], &field(9, &number.to_le_bytes())))
}

/// A step with `more` fields.
fn step(kind: &str, inputs: &[&str], output: &str, more: &[u8]) -> Vec<u8> {
    let inputs = inputs.iter().flat_map(|name| field(1, name.as_bytes()));
    let mut node: Vec<u8> = inputs.collect();
    node.extend(field(2, output.as_bytes()));
    node.extend(field(4, kind.as_bytes()));
    node.extend(more);
    field(1, &node)
}

fn read_graph(parts: &[Vec<u8>], budget: &mut Budget) -> Result<Weights, Error> {
    let graph = field(7, &parts.concat());
    // What comes before and after is not read.
    let model = [
        &[0x08, 9][..],
        &field(2, b"pytorch"),
        &graph,
        &field(8, b"x"),
    ]
    .concat();
    let mut file = tempfile::tempfile().unwrap();
    file.write_all(&model).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    read(file, budget)
}

fn graph(parts: &[Vec<u8>]) -> Weights {
    read_graph(parts, &mut Budget::new(1000)).unwrap()
}

#[test]
fn a_matrix_has_the_name_of_the_list_that_is_added_to_it() {
    let mut weights = graph(&[
        fractions("a.weight", &[1, 2], &[1.0, 2.0]),
        fractions("onnx::MatMul_7", &[2, 1], &[3.0, 4.0]),
        fractions("onnx::MatMul_8", &[1, 1], &[5.0]),
        fractions("other", &[1], &[6.0]),
        step("MatMul", &["x", "onnx::MatMul_7"], "y", &[]),
        step("Add", &["b.bias", "y"], "z", &[]),
        step("MatMul", &["z", "onnx::MatMul_8"], "u", &[]),
        step("Add", &["u", "c.bias"], "v", &[]),
    ]);
    let tensor = |shape: [usize; 2], data: &[f32], is_by_input| Tensor {
        shape: shape.to_vec(),
        data: data.to_vec(),
        is_by_input,
    };
    assert_eq!(
        weights.tensors.remove("a.weight"),
        Some(tensor([1, 2], &[1.0, 2.0], false))
    );
    assert_eq!(
        weights.tensors.remove("b.weight"),
        Some(tensor([2, 1], &[3.0, 4.0], true))
    );
    assert_eq!(
        weights.tensors.remove("c.weight"),
        Some(tensor([1, 1], &[5.0], true))
    );
    assert_eq!(weights.tensors.len(), 1);
}

#[test]
fn numbers_that_two_parts_share_are_under_both_names() {
    let mut weights = graph(&[
        fractions("a.bias", &[1], &[1.0]),
        fractions("b.bias", &[1], &[2.0]),
        step("Identity", &["a.bias"], "c.bias", &[]),
        step("Identity", &["a.bias"], "b.bias", &[]),
    ]);
    let [a, b, c] = ["a.bias", "b.bias", "c.bias"].map(|name| weights.vector(name).unwrap()[0]);
    assert_eq!(
        [a, b, c].map(f32::to_bits),
        [1.0_f32, 2.0, 1.0].map(f32::to_bits)
    );
}

fn constant(output: &str, tensor: &[u8]) -> Vec<u8> {
    let attribute = [field(1, b"value"), field(5, tensor)].concat();
    // Only the first output counts.
    let more = [field(2, b"another"), field(5, &attribute)].concat();
    step("Constant", &[], output, &more)
}

#[test]
fn sizes_beside_each_other_are_pairs() {
    let weights = graph(&[
        whole("heads", 12),
        constant(
            "each",
            &tensor("", 7, &[], &field(9, &64_i64.to_le_bytes())),
        ),
        whole("rest", -1),
        step("Concat", &["batch", "heads", "each"], "shape", &[]),
        step("Concat", &["heads", "rest"], "shape", &[]),
    ]);
    assert_eq!(weights.pairs, [(0, 12), (12, 64), (12, 0)]);
}

fn approximate(how: &str) -> Vec<u8> {
    field(
        5,
        &[field(1, b"approximate"), field(4, how.as_bytes())].concat(),
    )
}

#[rstest]
#[case::erf(&[("Erf", vec![])], Some(Activation::Gelu))]
#[case::erf_beside_a_pooler(&[("Erf", vec![]), ("Tanh", vec![])], Some(Activation::Gelu))]
#[case::tanh(&[("Tanh", vec![])], Some(Activation::GeluTanh))]
#[case::relu(&[("Relu", vec![])], Some(Activation::Relu))]
#[case::relu_beside_a_pooler(&[("Relu", vec![]), ("Tanh", vec![])], Some(Activation::Relu))]
#[case::relu_in_the_head(&[("Erf", vec![]), ("Relu", vec![])], Some(Activation::Gelu))]
#[case::gelu(&[("Gelu", approximate("none"))], Some(Activation::Gelu))]
#[case::faster_gelu(&[("Gelu", approximate("tanh"))], Some(Activation::GeluTanh))]
#[case::another_word(&[("Gelu", field(5, &[field(1, b"x"), field(4, b"tanh")].concat()))], Some(Activation::Gelu))]
#[case::nothing(&[("Softmax", vec![])], None)]
fn the_curve_is_in_the_steps(
    #[case] steps: &[(&str, Vec<u8>)],
    #[case] expected: Option<Activation>,
) {
    let steps: Vec<_> = steps
        .iter()
        .map(|(kind, more)| step(kind, &["x"], "y", more))
        .collect();
    assert_eq!(graph(&steps).activation, expected);
}

#[test]
fn each_softmax_is_a_layer() {
    let softmax = step("Softmax", &["x"], "y", &[]);
    assert_eq!(graph(&[softmax.clone(), softmax]).layers, 2);
}

#[test]
fn a_scaling_step_says_its_epsilon() {
    let epsilon = [
        field(1, b"epsilon"),
        [&[0x15][..], &1e-7_f32.to_le_bytes()].concat(),
    ]
    .concat();
    let axis = [
        field(1, b"axis"),
        [&[0x15][..], &1.0_f32.to_le_bytes()].concat(),
    ]
    .concat();
    let more = [field(5, &epsilon), field(5, &axis)].concat();
    let weights = graph(&[step("LayerNormalization", &["x"], "y", &more)]);
    assert_eq!(weights.epsilon, Some(1e-7));
}

#[rstest]
#[case::of_the_sum("sum", Some(1e-7))]
#[case::of_something_else("x", None)]
fn older_files_add_the_epsilon_before_a_root(#[case] input: &str, #[case] expected: Option<f32>) {
    let weights = graph(&[
        fractions("small", &[], &[1e-7]),
        step("Add", &["x", "small"], "sum", &[]),
        step("Sqrt", &[input], "root", &[]),
    ]);
    assert_eq!(weights.epsilon, expected);
}

#[test]
fn sizes_may_stand_in_one_field() {
    let shape = [0x0a, 2, 1, 2];
    let numbers = field(9, &[0; 8]);
    let packed = [&shape[..], &[0x10, 1], &field(8, b"a.weight"), &numbers].concat();
    let weights = graph(&[field(5, &packed)]);
    assert_eq!(weights.tensors["a.weight"].shape, [1, 2]);
}

#[test]
fn numbers_of_other_kinds_are_passed_over() {
    let doubles = field(5, &tensor("a.weight", 11, &[1], &field(9, &[0; 8])));
    let several = field(5, &tensor("sizes", 7, &[2], &field(9, &[0; 16])));
    let weights = graph(&[
        doubles,
        several,
        step("Concat", &["sizes", "a.weight"], "y", &[]),
    ]);
    assert!(weights.tensors.is_empty());
    assert_eq!(weights.pairs, [(0, 0)]);
    let double = field(5, &tensor("b", 11, &[1], &field(9, &12_i64.to_le_bytes())));
    let weights = graph(&[whole("a", 3), double, step("Concat", &["a", "b"], "y", &[])]);
    assert_eq!(weights.pairs, [(3, 0)]);
}

#[rstest]
#[case::another_size(fractions("a", &[3], &[1.0, 2.0]), "The model cannot be used: the file is damaged")]
#[case::another_file(
    field(5, &tensor("a", 1, &[3], &[0x70, 1])),
    "The model cannot be used: it keeps numbers in another file"
)]
#[case::too_large(
    fractions("a", &[4], &[0.0; 4]),
    "The model needs more than the 12 bytes of memory that are left for models"
)]
#[case::cut_off(vec![0x2a, 100, 1], "The model cannot be read: the file is damaged")]
fn other_files_are_refused(#[case] part: Vec<u8>, #[case] reason: &str) {
    let refused = read_graph(&[part], &mut Budget::new(12)).unwrap_err();
    assert_eq!(refused.to_string(), reason);
}

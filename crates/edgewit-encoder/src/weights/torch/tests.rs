//! Small archives, written by hand. `crate::tests` reads those that `PyTorch` writes.

use std::io::{Seek, SeekFrom, Write};

use rstest::rstest;
use zip::{ZipWriter, write::SimpleFileOptions};

use super::{super::Head, *};

fn read_files(files: &[(&str, &[u8])], budget: &mut Budget) -> Result<Weights, Error> {
    let mut archive = ZipWriter::new(tempfile::tempfile().unwrap());
    for (name, bytes) in files {
        archive
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        archive.write_all(bytes).unwrap();
    }
    let mut file = archive.finish().unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    read(file, budget)
}

fn text(text: &str) -> Vec<u8> {
    let size = u32::try_from(text.len()).unwrap().to_le_bytes();
    [b"X", &size[..], text.as_bytes()].concat()
}

/// A tuple of sizes.
fn sizes(sizes: &[u8]) -> Vec<u8> {
    let items = sizes.iter().flat_map(|size| [b'K', *size]);
    [b"(".to_vec(), items.collect(), b"t".to_vec()].concat()
}

/// A tensor in the storage `0`, as `torch.save` writes it.
fn tensor(kind: &str, start: u8, shape: &[u8], steps: &[u8]) -> Vec<u8> {
    [
        b"ctorch._utils\n_rebuild_tensor_v2\n((".to_vec(),
        text("storage"),
        format!("ctorch\n{kind}\n").into_bytes(),
        text("0"),
        text("cpu"),
        b"K\x09tQ".to_vec(),
        vec![b'K', start],
        sizes(shape),
        sizes(steps),
        b"\x89NtR".to_vec(),
    ]
    .concat()
}

/// An object of `class` with these parts.
fn object(class: &str, parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let (module, name) = class.rsplit_once('.').unwrap();
    let mut object = format!("c{module}\n{name}\n").into_bytes();
    object.extend(b")\x81}(");
    for (name, part) in parts {
        object.extend(text(name));
        object.extend(part);
    }
    object.extend(b"ub");
    object
}

fn pickle(value: &[u8]) -> Vec<u8> {
    [b"\x80\x02", value, b"."].concat()
}

const PLENTY: usize = 1000;

/// Reads a model with the tensor `of`, among the numbers 0 to 3.
fn read_tensor(of: Vec<u8>, budget: usize) -> Result<Weights, Error> {
    let numbers = [0.0_f32, 1.0, 2.0, 3.0].map(f32::to_le_bytes).concat();
    let inner = object(
        "__torch__.Inner",
        &[("weight", of), ("training", b"\x89".to_vec())],
    );
    let model = pickle(&object(
        "__torch__.Model",
        &[("a", inner), ("name", text("x"))],
    ));
    read_files(
        &[("m/data.pkl", &model), ("m/data/0", &numbers)],
        &mut Budget::new(budget),
    )
}

#[rstest]
#[case::whole(tensor("FloatStorage", 0, &[2, 2], &[2, 1]), &[0.0, 1.0, 2.0, 3.0])]
#[case::a_part(tensor("FloatStorage", 1, &[1, 2], &[9, 1]), &[1.0, 2.0])]
fn a_part_has_its_numbers_under_its_name(#[case] tensor: Vec<u8>, #[case] numbers: &[f32]) {
    let weights = read_tensor(tensor, 16).unwrap();
    assert_eq!(weights.tensors.len(), 1);
    let tensor = &weights.tensors["a.weight"];
    assert_eq!(
        (tensor.data.as_slice(), tensor.is_by_input),
        (numbers, false)
    );
}

#[test]
fn whole_numbers_are_passed_over() {
    let weights = read_tensor(tensor("LongStorage", 0, &[2], &[1]), 0).unwrap();
    assert!(weights.tensors.is_empty());
}

#[rstest]
#[case::half(
    tensor("HalfStorage", 0, &[2], &[1]),
    "The model cannot be used: [a.weight] has numbers of [torch.HalfStorage]; Edgewit reads [torch.FloatStorage]"
)]
#[case::turned(tensor("FloatStorage", 0, &[2, 2], &[1, 2]), "The model cannot be used: [a.weight] is not in one piece")]
#[case::too_large(
    tensor("FloatStorage", 0, &[3], &[1]),
    "The model needs more than the 8 bytes of memory that are left for models"
)]
#[case::cut_off(tensor("FloatStorage", 3, &[2], &[1]), "The model cannot be read: failed to fill whole buffer")]
#[case::other_arguments(
    b"ctorch._utils\n_rebuild_tensor_v2\n)R".to_vec(),
    "The model cannot be used: [a.weight] cannot be read"
)]
fn other_tensors_are_refused(#[case] tensor: Vec<u8>, #[case] reason: &str) {
    assert_eq!(read_tensor(tensor, 8).unwrap_err().to_string(), reason);
}

#[test]
fn other_archives_are_refused() {
    let refused = |files: &[(&str, &[u8])]| {
        let refused = read_files(files, &mut Budget::new(PLENTY));
        refused.unwrap_err().to_string()
    };
    let none = refused(&[("m/version", b"3")]);
    assert_eq!(
        none,
        "The model cannot be used: it is no TorchScript file: it has no [data.pkl]"
    );
    let damaged = refused(&[("m/data.pkl", b"x")]);
    assert_eq!(
        damaged,
        "The model cannot be used: [data.pkl] cannot be read"
    );
    let lone = pickle(&object(
        "__torch__.M",
        &[("a", tensor("FloatStorage", 0, &[1], &[1]))],
    ));
    assert_eq!(
        refused(&[("m/data.pkl", &lone)]),
        "The model cannot be used: it has no [m/data/0]"
    );
    let file = tempfile::tempfile().unwrap();
    let empty = read(file, &mut Budget::new(PLENTY))
        .unwrap_err()
        .to_string();
    assert!(
        empty.starts_with("The model cannot be used: it is no TorchScript file: "),
        "{empty}"
    );
}

/// What the code of a model says.
fn said(code: &str) -> Weights {
    let mut weights = Weights::default();
    weights.read_code(code);
    weights
}

#[rstest]
#[case::gelu("x = torch.gelu(y)", Some(Activation::Gelu))]
#[case::faster_gelu("x = torch.gelu(y, approximate=\"tanh\")", Some(Activation::GeluTanh))]
#[case::by_steps(
    "x = torch.tanh(torch.add(y, torch.pow(y, 3.)))",
    Some(Activation::GeluTanh)
)]
#[case::pooler("x = torch.tanh(y)", None)]
#[case::power("x = torch.pow(y, 2)", None)]
#[case::relu_in_the_head("x = torch.gelu(y)\nz = torch.relu(x)", Some(Activation::Gelu))]
#[case::relu("x = torch.relu(y)", Some(Activation::Relu))]
fn the_curve_is_in_the_code(#[case] code: &str, #[case] expected: Option<Activation>) {
    assert_eq!(said(code).activation, expected);
}

#[rstest]
#[case::written("torch.layer_norm(x, [8], w, b, 9.9999999999999998e-13)", Some(1e-12))]
#[case::as_usual("torch.layer_norm(x, [8], w, b)", Some(1e-5))]
#[case::of_something_else("torch.add(x, 1.5)", None)]
fn the_epsilon_is_in_the_code(#[case] code: &str, #[case] expected: Option<f32>) {
    assert_eq!(said(code).epsilon, expected);
}

#[test]
fn heads_and_layers_are_in_the_code() {
    let code = "_0 = [batch, length, 12, 64]\n_1 = torch.softmax(x, -1)\n_2 = torch.scaled_dot_product_attention(q, k, v)\n\
                _3 = [1, x]\n_4 = [7]\n";
    let weights = said(code);
    assert_eq!(weights.pairs, [(12, 64)]);
    assert_eq!(weights.layers, 2);
}

/// The code of the class that pools.
const POOLING: &[u8] = b"class Pooling(Module):\n  return torch.sum(x, 1)\n";

#[rstest]
#[case::with_tanh(
    "class Dense(Module):\n  activation_function : __torch__.torch.nn.modules.activation.Tanh\n",
    true
)]
#[case::without(
    "class Dense(Module):\n  activation_function : __torch__.torch.nn.modules.linear.Identity\n",
    false
)]
fn a_script_may_make_one_vector_itself(#[case] code: &str, #[case] is_tanh: bool) {
    let linear = object(
        "__torch__.Linear",
        &[("weight", tensor("FloatStorage", 0, &[1], &[1]))],
    );
    let model = pickle(&object(
        "__torch__.Model",
        &[
            ("1", object("__torch__.st.Pooling", &[])),
            (
                "2",
                object("__torch__.st.dense.Dense", &[("linear", linear)]),
            ),
            ("3", object("__torch__.st.Normalize", &[])),
            ("4", object("__torch__.other.Dense", &[])),
        ],
    ));
    let files: &[(&str, &[u8])] = &[
        ("m/data.pkl", &model),
        ("m/data/0", &[0; 4]),
        ("m/code/__torch__/st.py", POOLING),
        ("m/code/__torch__/st/dense.py", code.as_bytes()),
    ];
    let head = read_files(files, &mut Budget::new(PLENTY)).unwrap().head;
    let dense = Dense {
        name: "2.linear".to_owned(),
        is_tanh,
    };
    let pooling = String::from_utf8(POOLING.to_vec()).unwrap();
    assert_eq!(
        head,
        Head {
            pooling: Some(pooling),
            dense: Some(dense),
            is_normalized: true,
            is_sigmoid: false,
            words: None,
        }
    );
}

#[test]
fn a_model_without_such_steps_has_no_head() {
    let weights = read_tensor(tensor("FloatStorage", 0, &[1], &[1]), PLENTY).unwrap();
    assert_eq!(weights.head, Head::default());
}

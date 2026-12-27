//! ONNX files: a graph of small steps, and the numbers that they use.
//!
//! `PyTorch` writes most numbers under their own names. A matrix that it has turned around gets a made-up one, so that is
//! named after the list which the next step adds.
//! <https://github.com/onnx/onnx/blob/main/onnx/onnx.proto>

use std::{
    collections::HashMap,
    fs::File,
    io::{BufRead, BufReader, Seek},
};

use super::{
    Activation, Budget, Tensor, Weights, Words, floats,
    protobuf::{self, Message, Value},
};
use crate::Error;

/// `TensorProto.DataType`.
const FLOAT: u64 = 1;
const INT64: u64 = 7;

/// One step of the graph.
#[derive(Debug, Default)]
struct Node {
    kind: String,
    inputs: Vec<String>,
    output: String,
    /// The number that a `Constant` is, when it is a single one.
    constant: Option<Constant>,
    epsilon: Option<f32>,
    is_tanh: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Constant {
    Whole(usize),
    Fraction(f32),
}

/// The numbers of a `TensorProto`: a tensor of fractions, or a single number.
enum Read {
    Tensor(Tensor),
    Constant(Constant),
    Other,
}

/// Reads an ONNX file.
///
/// # Errors
///
/// It is damaged, or needs more than `budget`.
pub fn read(file: File, budget: &mut Budget) -> Result<Weights, Error> {
    let size = file.metadata()?.len();
    let mut from = BufReader::new(file);
    let mut model = Message::new(&mut from, size)?;
    let mut graph = Graph::default();
    while let Some(field) = model.next()? {
        match (field.number, field.value) {
            (7, Value::Bytes(size)) => graph.read(model.from, size, budget)?,
            (_, value) => model.pass(value)?,
        }
    }
    Ok(graph.finish())
}

#[derive(Debug, Default)]
struct Graph {
    weights: Weights,
    constants: HashMap<String, Constant>,
    nodes: Vec<Node>,
}

impl Graph {
    fn read<R: BufRead + Seek>(
        &mut self,
        from: &mut R,
        size: u64,
        budget: &mut Budget,
    ) -> Result<(), Error> {
        let mut graph = Message::new(from, size)?;
        while let Some(field) = graph.next()? {
            match (field.number, field.value) {
                (1, Value::Bytes(size)) => {
                    let node = node(graph.from, size, budget)?;
                    self.nodes.push(node);
                }
                (5, Value::Bytes(size)) => {
                    let (name, read) = tensor(graph.from, size, budget)?;
                    match read {
                        Read::Tensor(tensor) => self.weights.put(name, tensor),
                        Read::Constant(constant) => {
                            self.constants.insert(name, constant);
                        }
                        Read::Other => {}
                    }
                }
                (_, value) => graph.pass(value)?,
            }
        }
        Ok(())
    }

    fn finish(mut self) -> Weights {
        for node in &self.nodes {
            if let Some(constant) = node.constant {
                self.constants.insert(node.output.clone(), constant);
            }
        }
        self.name_matrices();
        let mut before_root = None;
        let mut words = Words::default();
        // What is multiplied with a number.
        let mut shares: HashMap<&str, f32> = HashMap::new();
        for node in &self.nodes {
            let weights = &mut self.weights;
            match node.kind.as_str() {
                "Softmax" => weights.layers += 1,
                "Erf" => weights.activation = Some(Activation::Gelu),
                "Gelu" if !node.is_tanh => weights.activation = Some(Activation::Gelu),
                "Gelu" | "Tanh" => {
                    weights.activation.get_or_insert(Activation::GeluTanh);
                }
                // The head of a model that compares texts may have one too, which says nothing of the layers.
                "Relu" => {
                    weights.activation.get_or_insert(Activation::Relu);
                }
                "Log" => words.logs += 1,
                "Mul" => {
                    let numbers = node.inputs.iter().map(|input| self.constants.get(input));
                    for number in numbers.flatten() {
                        if let Constant::Fraction(number) = number {
                            shares.insert(&node.output, *number);
                        }
                    }
                }
                "Greater" => {
                    let share = node
                        .inputs
                        .get(1)
                        .and_then(|least| shares.get(least.as_str()));
                    words.share = share.copied().unwrap_or(words.share);
                }
                "Sigmoid" => weights.head.is_sigmoid = true,
                "LayerNormalization" => weights.epsilon = node.epsilon,
                // Older files have the steps of a layer normalization one by one: the root of a sum with it.
                "Add" => {
                    before_root =
                        node.inputs
                            .iter()
                            .find_map(|input| match self.constants.get(input) {
                                Some(Constant::Fraction(number)) => Some((*number, &node.output)),
                                _ => None,
                            });
                }
                "Sqrt" => {
                    if let Some((number, output)) = before_root
                        && node.inputs.contains(output)
                    {
                        weights.epsilon = Some(number);
                    }
                }
                "Concat" => {
                    let numbers = node
                        .inputs
                        .iter()
                        .map(|input| match self.constants.get(input) {
                            Some(Constant::Whole(number)) => *number,
                            _ => 0,
                        });
                    let numbers: Vec<usize> = numbers.collect();
                    let pairs = numbers.windows(2).map(|pair| (pair[0], pair[1]));
                    weights.pairs.extend(pairs);
                }
                _ => {}
            }
        }
        self.weights.head.words = (words.logs > 0).then_some(words);
        self.weights
    }

    /// Gives each matrix that a `MatMul` uses the name of the list that is added next, and numbers under several names
    /// each of them.
    fn name_matrices(&mut self) {
        let tensors = &mut self.weights.tensors;
        let mut other_names: Vec<(&str, &str)> = Vec::new();
        let mut waiting: HashMap<&str, &str> = HashMap::new();
        for node in &self.nodes {
            match (node.kind.as_str(), node.inputs.as_slice()) {
                ("Identity", [input]) => other_names.push((node.output.as_str(), input.as_str())),
                ("MatMul", [_, matrix]) => {
                    waiting.insert(&node.output, matrix);
                }
                ("Add", [one, other]) => {
                    for (added, sum) in [(one, other), (other, one)] {
                        if let Some(name) = added.strip_suffix(".bias")
                            && let Some(matrix) = waiting.remove(sum.as_str())
                            && let Some(mut tensor) = tensors.remove(matrix)
                        {
                            tensor.is_by_input = true;
                            tensors.insert(format!("{name}.weight"), tensor);
                        }
                    }
                }
                _ => {}
            }
        }
        for (name, input) in other_names {
            if let Some(tensor) = tensors.get(input) {
                let copy = Tensor {
                    shape: tensor.shape.clone(),
                    data: tensor.data.clone(),
                    is_by_input: tensor.is_by_input,
                };
                tensors.entry(name.to_owned()).or_insert(copy);
            }
        }
    }
}

/// Reads a `NodeProto`.
fn node<R: BufRead + Seek>(from: &mut R, size: u64, budget: &mut Budget) -> Result<Node, Error> {
    let mut message = Message::new(from, size)?;
    let mut node = Node::default();
    while let Some(field) = message.next()? {
        match (field.number, field.value) {
            (1, Value::Bytes(size)) => node.inputs.push(message.text(size)?),
            (2, Value::Bytes(size)) if node.output.is_empty() => {
                node.output = message.text(size)?;
            }
            (4, Value::Bytes(size)) => node.kind = message.text(size)?,
            (5, Value::Bytes(size)) => attribute(message.from, size, &mut node, budget)?,
            (_, value) => message.pass(value)?,
        }
    }
    Ok(node)
}

/// Reads an `AttributeProto`.
fn attribute<R: BufRead + Seek>(
    from: &mut R,
    size: u64,
    node: &mut Node,
    budget: &mut Budget,
) -> Result<(), Error> {
    let mut message = Message::new(from, size)?;
    let mut name = String::new();
    while let Some(field) = message.next()? {
        match (field.number, field.value) {
            (1, Value::Bytes(size)) => name = message.text(size)?,
            (2, Value::Four(bytes)) if name == "epsilon" => {
                node.epsilon = Some(f32::from_le_bytes(bytes));
            }
            (4, Value::Bytes(size)) if name == "approximate" => {
                node.is_tanh = message.text(size)? == "tanh";
            }
            (5, Value::Bytes(size)) => {
                if let (_, Read::Constant(constant)) = tensor(message.from, size, budget)? {
                    node.constant = Some(constant);
                }
            }
            (_, value) => message.pass(value)?,
        }
    }
    Ok(())
}

/// Reads a `TensorProto`, with its name.
fn tensor<R: BufRead + Seek>(
    from: &mut R,
    size: u64,
    budget: &mut Budget,
) -> Result<(String, Read), Error> {
    let mut message = Message::new(from, size)?;
    let mut name = String::new();
    let mut shape = Vec::new();
    let mut kind = 0;
    let mut data = None;
    let mut whole = None;
    let mut is_elsewhere = false;
    while let Some(field) = message.next()? {
        match (field.number, field.value) {
            (1, Value::Number(size)) => shape.push(dimension(size)?),
            (1, Value::Bytes(size)) => {
                let bytes = message.bytes(size)?;
                let mut rest = bytes.as_slice();
                while !rest.is_empty() {
                    shape.push(dimension(protobuf::number(&mut rest)?)?);
                }
            }
            (2, Value::Number(number)) => kind = number,
            // The data comes after the type and the dimensions in every file that ONNX's own library writes.
            (4 | 9, Value::Bytes(size)) if kind == FLOAT => {
                let count = budget.take(&shape)?;
                if size != u64::try_from(count * size_of::<f32>()).unwrap_or(u64::MAX) {
                    return Err(Error::model("the file is damaged"));
                }
                data = Some(floats(message.from, count)?);
            }
            (9, Value::Bytes(size)) if kind == INT64 && size == 8 => {
                let bytes = message.bytes(size)?;
                whole = bytes.as_slice().try_into().ok().map(i64::from_le_bytes);
            }
            (8, Value::Bytes(size)) => name = message.text(size)?,
            (14, Value::Number(place)) => is_elsewhere = place == 1,
            (_, value) => message.pass(value)?,
        }
    }
    if is_elsewhere {
        return Err(Error::model("it keeps numbers in another file"));
    }
    let whole = whole.and_then(|number| usize::try_from(number).ok());
    let read = match (whole, data) {
        (Some(number), _) => Read::Constant(Constant::Whole(number)),
        (None, Some(data)) => match data.as_slice() {
            [number] if shape.is_empty() => Read::Constant(Constant::Fraction(*number)),
            _ => Read::Tensor(Tensor {
                shape,
                data,
                is_by_input: false,
            }),
        },
        (None, None) => Read::Other,
    };
    Ok((name, read))
}

fn dimension(size: u64) -> Result<usize, Error> {
    usize::try_from(size).map_err(|_| Error::model("the file is damaged"))
}

#[cfg(test)]
mod tests;

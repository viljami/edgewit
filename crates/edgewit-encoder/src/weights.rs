//! What a model file holds: numbers under the names that the model's parts have in `PyTorch`, and what else its code says.

mod onnx;
mod pickle;
mod protobuf;
mod torch;

use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::{self, Read},
    path::Path,
};

use ndarray::{Array1, Array2, ShapeBuilder};

use crate::Error;

/// How a layer bends its numbers between its two steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activation {
    Gelu,
    /// The faster formula of ALBERT and others.
    GeluTanh,
    Relu,
}

/// How a script makes one vector of those of all pieces.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Head {
    /// The script's own code for it, when it has any.
    pub pooling: Option<String>,
    pub dense: Option<Dense>,
    pub is_normalized: bool,
    /// Whether what comes out is brought between 0 and 1.
    pub is_sigmoid: bool,
    /// How it makes weights of words.
    pub words: Option<Words>,
}

/// How a sparse model makes weights of a text's numbers.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Words {
    /// How often the logarithm is taken.
    pub logs: usize,
    /// The share of the largest weight that a word needs more than.
    pub share: f32,
}

/// One more layer after that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dense {
    /// Where its numbers are.
    pub name: String,
    pub is_tanh: bool,
}

/// Numbers with their dimensions.
#[derive(Debug, Default, PartialEq)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
    /// Whether a matrix has a row for each number that goes in. `PyTorch` has a row for each that comes out.
    pub is_by_input: bool,
}

/// The end of the name of the table with a vector for each piece.
pub const VOCABULARY: &str = "embeddings.word_embeddings.weight";

/// What a model file holds.
#[derive(Debug, Default)]
pub struct Weights {
    tensors: HashMap<String, Tensor>,
    /// The names of matrices that are the table of the vocabulary once more, so that it is not kept twice.
    pub tied: HashSet<String>,
    /// The parts that attention may have: pairs of numbers that stand side by side in the model's code.
    pub pairs: Vec<(usize, usize)>,
    /// What keeps the scaling of numbers from dividing by zero.
    pub epsilon: Option<f32>,
    pub activation: Option<Activation>,
    /// How often attention is paid: the number of layers.
    pub layers: usize,
    pub head: Head,
}

/// What still fits.
#[derive(Debug)]
pub struct Budget {
    most: usize,
    left: usize,
}

impl Budget {
    #[must_use]
    pub const fn new(bytes: usize) -> Self {
        Self {
            most: bytes,
            left: bytes,
        }
    }

    /// Takes room for `shape`, and says how many numbers it has.
    fn take(&mut self, shape: &[usize]) -> Result<usize, Error> {
        let count = shape
            .iter()
            .try_fold(1_usize, |count, size| count.checked_mul(*size));
        let bytes = count.and_then(|count| count.checked_mul(size_of::<f32>()));
        let left = bytes.and_then(|bytes| self.left.checked_sub(bytes));
        self.left = left.ok_or(Error::Memory { most: self.most })?;
        Ok(count.unwrap_or_default())
    }

    /// The bytes that are in use.
    #[must_use]
    pub const fn used(&self) -> usize {
        self.most - self.left
    }
}

impl Weights {
    /// Reads the file at `path`: ONNX, or `TorchScript`.
    ///
    /// # Errors
    ///
    /// It cannot be read, holds something else, or needs more than `budget`.
    pub fn read(path: &Path, budget: &mut Budget) -> Result<Self, Error> {
        let file = File::open(path)?;
        if path.extension().is_some_and(|kind| kind == "onnx") {
            onnx::read(file, budget)
        } else {
            torch::read(file, budget)
        }
    }

    /// Adds numbers under `name`.
    pub fn put(&mut self, name: String, tensor: Tensor) {
        self.tensors.insert(name, tensor);
    }

    /// What is before the names of the parts of the transformer, when there is one.
    #[must_use]
    pub fn prefix(&self) -> Option<String> {
        self.tensors
            .keys()
            .filter_map(|name| name.strip_suffix(VOCABULARY))
            .min_by_key(|prefix| prefix.len())
            .map(str::to_owned)
    }

    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.tensors.contains_key(name)
    }

    fn take(&mut self, name: &str, dimensions: usize) -> Result<Tensor, Error> {
        let tensor = self
            .tensors
            .remove(name)
            .ok_or_else(|| Error::model(format!("it has no [{name}]")))?;
        if tensor.shape.len() == dimensions {
            return Ok(tensor);
        }
        let shape = tensor.shape;
        Err(Error::model(format!("[{name}] has the shape {shape:?}")))
    }

    /// The list of numbers `name`, which goes out of the file's hands.
    ///
    /// # Errors
    ///
    /// It is not there, or is something else.
    pub fn vector(&mut self, name: &str) -> Result<Array1<f32>, Error> {
        Ok(Array1::from_vec(self.take(name, 1)?.data))
    }

    /// The table `name`, with a row for each entry.
    ///
    /// # Errors
    ///
    /// It is not there, or is something else.
    pub fn table(&mut self, name: &str) -> Result<Array2<f32>, Error> {
        let tensor = self.take(name, 2)?;
        let shape = (tensor.shape[0], tensor.shape[1]);
        Array2::from_shape_vec(shape, tensor.data)
            .map_err(|_| Error::model(format!("[{name}] is damaged")))
    }

    /// The matrix `name`, with a row for each number that goes in.
    ///
    /// # Errors
    ///
    /// It is not there, or is something else.
    pub fn matrix(&mut self, name: &str) -> Result<Array2<f32>, Error> {
        let tensor = self.take(name, 2)?;
        let matrix = if tensor.is_by_input {
            Array2::from_shape_vec((tensor.shape[0], tensor.shape[1]), tensor.data)
        } else {
            Array2::from_shape_vec((tensor.shape[1], tensor.shape[0]).f(), tensor.data)
        };
        matrix.map_err(|_| Error::model(format!("[{name}] is damaged")))
    }
}

/// The next `count` numbers.
fn floats(from: &mut impl Read, count: usize) -> io::Result<Vec<f32>> {
    let mut numbers = Vec::with_capacity(count);
    let mut bytes = [0; 16 << 10];
    while numbers.len() < count {
        let size = bytes.len().min((count - numbers.len()) * size_of::<f32>());
        from.read_exact(&mut bytes[..size])?;
        let (read, _) = bytes[..size].as_chunks::<4>();
        numbers.extend(read.iter().map(|one| f32::from_le_bytes(*one)));
    }
    Ok(numbers)
}

#[cfg(test)]
mod tests;

//! `TorchScript` files: a ZIP archive with a pickle of the model's parts, the numbers of each, and the code that uses them.
//! The code is not run. The parts say what kind of model it is, and a few numbers are read out of the code.

mod ends;

use std::{
    borrow::Cow,
    fs::File,
    io::{BufReader, Read},
};

use zip::ZipArchive;

use self::ends::Least;
use super::{
    Activation, Budget, Dense, Tensor, VOCABULARY, Weights, Words, floats,
    pickle::{self, Value},
};
use crate::Error;

/// The most bytes that the pickle or a file of code has; those of large models have a few hundred thousand.
const MOST: u64 = 64 << 20;

type Archive = ZipArchive<BufReader<File>>;

/// A list of numbers in the archive, and which of them a part uses.
#[derive(Debug, Clone, PartialEq)]
struct Stored {
    key: String,
    start: usize,
    shape: Vec<usize>,
}

/// A part of the model: its place in it, and the name of its class.
#[derive(Debug, Default)]
struct Parts {
    classes: Vec<(String, String)>,
    tensors: Vec<(String, Stored)>,
}

/// Reads a `TorchScript` file.
///
/// # Errors
///
/// It is damaged, has numbers in a form that Edgewit does not read, or needs more than `budget`.
pub fn read(file: File, budget: &mut Budget) -> Result<Weights, Error> {
    let mut archive = ZipArchive::new(BufReader::new(file))
        .map_err(|err| Error::model(format!("it is no TorchScript file: {err}")))?;
    let pickle = archive
        .file_names()
        .filter_map(Result::ok)
        .find(|name| name.ends_with("/data.pkl"))
        .map(Cow::into_owned)
        .ok_or_else(|| Error::model("it is no TorchScript file: it has no [data.pkl]"))?;
    let root = pickle.trim_end_matches("data.pkl").to_owned();
    let model = pickle::read(&bytes(&mut archive, &pickle)?)
        .ok_or_else(|| Error::model("[data.pkl] cannot be read"))?;
    let mut parts = Parts::default();
    parts.walk(&model, String::new())?;
    let mut weights = Weights::default();
    let mut vocabulary = None;
    for (name, stored) in parts.tensors {
        if name.ends_with(VOCABULARY) {
            vocabulary = Some(stored.clone());
        } else if vocabulary.as_ref() == Some(&stored) {
            weights.tied.insert(name);
            continue;
        }
        let tensor = tensor(&mut archive, &root, &stored, budget)?;
        weights.put(name, tensor);
    }
    let codes: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| name.ends_with(".py"))
        .map(Cow::into_owned)
        .collect();
    for name in codes {
        let code = String::from_utf8_lossy(&bytes(&mut archive, &name)?).into_owned();
        weights.read_code(&code);
        if let Some((logs, least)) = ends::read(&code) {
            let share = match least {
                Least::None => Some(0.0),
                Least::Share(share) => Some(share),
                Least::Constant(at) => constant(&mut archive, &root, at)?,
                Least::Other => None,
            };
            let share = share.ok_or_else(|| {
                Error::model("its script drops words in a way that Edgewit does not know")
            })?;
            weights.head.words = Some(Words { logs, share });
        }
    }
    for (place, class) in parts.classes {
        let kind = class.rsplit('.').next().unwrap_or_default();
        match kind {
            "Pooling" => {
                let code = code_of(&mut archive, &root, &class)?;
                weights.head.pooling = Some(code);
            }
            "Normalize" => weights.head.is_normalized = true,
            "Dense" if weights.has(&format!("{place}.linear.weight")) => {
                let code = code_of(&mut archive, &root, &class)?;
                weights.head.dense = Some(Dense {
                    name: format!("{place}.linear"),
                    is_tanh: code.contains(".Tanh\n"),
                });
            }
            _ => {}
        }
    }
    Ok(weights)
}

fn bytes(archive: &mut Archive, name: &str) -> Result<Vec<u8>, Error> {
    let entry = archive
        .by_name(name)
        .map_err(|_| Error::model(format!("it has no [{name}]")))?;
    let mut bytes = Vec::new();
    entry.take(MOST).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The number that is the constant `at` of the code; nothing when it is something else.
fn constant(archive: &mut Archive, root: &str, at: usize) -> Result<Option<f32>, Error> {
    let constants = pickle::read(&bytes(archive, &format!("{root}constants.pkl"))?);
    let read = || {
        let Value::List(constants) = constants? else {
            return None;
        };
        let Value::Made { of, .. } = constants.get(at)? else {
            return None;
        };
        let (kind, _, stored) = place(of)?;
        (stored.start == 0 && stored.shape.is_empty()).then_some((kind, stored.key))
    };
    let Some((kind, key)) = read() else {
        return Ok(None);
    };
    let bytes = bytes(archive, &format!("{root}constants/{key}"))?;
    let eight = bytes.first_chunk().copied();
    let written = match kind.as_str() {
        "torch.DoubleStorage" => eight.map(|number| f64::from_le_bytes(number).to_string()),
        "torch.LongStorage" => eight.map(|number| i64::from_le_bytes(number).to_string()),
        _ => None,
    };
    Ok(written.and_then(|number| number.parse().ok()))
}

/// The code of `class`, `__torch__.a.b.Name`, which is in the file `code/__torch__/a/b.py`.
fn code_of(archive: &mut Archive, root: &str, class: &str) -> Result<String, Error> {
    let file = class.rsplit_once('.').map_or(class, |(file, _)| file);
    let name = format!("{root}code/{}.py", file.replace('.', "/"));
    Ok(String::from_utf8_lossy(&bytes(archive, &name)?).into_owned())
}

fn tensor(
    archive: &mut Archive,
    root: &str,
    stored: &Stored,
    budget: &mut Budget,
) -> Result<Tensor, Error> {
    let count = budget.take(&stored.shape)?;
    let name = format!("{root}data/{}", stored.key);
    let mut entry = archive
        .by_name(&name)
        .map_err(|_| Error::model(format!("it has no [{name}]")))?;
    let skipped = u64::try_from(stored.start.saturating_mul(size_of::<f32>())).unwrap_or(u64::MAX);
    std::io::copy(&mut entry.by_ref().take(skipped), &mut std::io::sink())?;
    Ok(Tensor {
        shape: stored.shape.clone(),
        data: floats(&mut entry, count)?,
        is_by_input: false,
    })
}

impl Parts {
    /// Collects the parts of `value`, which is at `place`.
    fn walk(&mut self, value: &Value, place: String) -> Result<(), Error> {
        let Value::Made { by, of } = value else {
            return Ok(());
        };
        if &**by == "torch._utils._rebuild_tensor_v2" {
            if let Some(stored) = stored(of, &place)? {
                self.tensors.push((place, stored));
            }
            return Ok(());
        }
        let Value::Dict(state) = &**of else {
            return Ok(());
        };
        for (key, value) in state.iter() {
            let name = key.text().unwrap_or_default();
            let place = if place.is_empty() {
                name.to_owned()
            } else {
                format!("{place}.{name}")
            };
            self.walk(value, place)?;
        }
        self.classes.push((place, by.to_string()));
        Ok(())
    }
}

/// The kind of numbers that a tensor made of `arguments` has, the steps between them, and where they are.
fn place(arguments: &Value) -> Option<(String, Vec<usize>, Stored)> {
    let Value::List(arguments) = arguments else {
        return None;
    };
    let [Value::Outside(storage), start, shape, steps, ..] = arguments.as_slice() else {
        return None;
    };
    let Value::List(storage) = &**storage else {
        return None;
    };
    let [_, kind, key, ..] = storage.as_slice() else {
        return None;
    };
    let stored = Stored {
        key: key.text()?.to_owned(),
        start: start.size()?,
        shape: shape.sizes()?,
    };
    Some((kind.text()?.to_owned(), steps.sizes()?, stored))
}

/// Where the numbers of a tensor are. Nothing for whole numbers, such as places in a text.
fn stored(arguments: &Value, name: &str) -> Result<Option<Stored>, Error> {
    let (kind, steps, stored) =
        place(arguments).ok_or_else(|| Error::model(format!("[{name}] cannot be read")))?;
    match kind.as_str() {
        "torch.FloatStorage" => {}
        "torch.HalfStorage" | "torch.DoubleStorage" | "torch.BFloat16Storage" => {
            return Err(Error::model(format!(
                "[{name}] has numbers of [{kind}]; Edgewit reads [torch.FloatStorage]"
            )));
        }
        _ => return Ok(None),
    }
    let mut step = 1;
    for (size, own) in stored.shape.iter().zip(&steps).rev() {
        if *size != 1 && *own != step {
            return Err(Error::model(format!("[{name}] is not in one piece")));
        }
        step *= size;
    }
    Ok(Some(stored))
}

impl Weights {
    /// Reads what one file of the model's code says about it.
    fn read_code(&mut self, code: &str) {
        self.head.is_sigmoid |= code.contains("torch.sigmoid(");
        self.layers += code.matches("torch.softmax(").count()
            + code.matches("torch.scaled_dot_product_attention(").count();
        for call in code.split("torch.gelu(").skip(1) {
            let arguments = call.split(')').next().unwrap_or_default();
            self.activation = Some(if arguments.contains("\"tanh\"") {
                Activation::GeluTanh
            } else {
                Activation::Gelu
            });
        }
        // The head of a model that compares texts may have one too, which says nothing of the layers.
        if code.contains("torch.relu(") {
            self.activation.get_or_insert(Activation::Relu);
        }
        if code.contains("torch.tanh(") && code.contains("torch.pow(") {
            self.activation = Some(Activation::GeluTanh);
        }
        for call in code.split("torch.layer_norm(").skip(1) {
            let arguments = call.split(')').next().unwrap_or_default();
            let number = arguments
                .split(',')
                .map(str::trim)
                .filter(|argument| argument.contains(['.', 'e']))
                .find_map(|argument| argument.parse().ok());
            // The code leaves out what is as usual.
            self.epsilon = Some(number.unwrap_or(1e-5));
        }
        for list in code.split(']') {
            let mut numbers = list.rsplit(',').map(|item| item.trim().parse().ok());
            if let (Some(Some(last)), Some(Some(before))) = (numbers.next(), numbers.next()) {
                self.pairs.push((before, last));
            }
        }
    }
}

#[cfg(test)]
mod tests;

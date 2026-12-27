//! The ZIP archive that a model comes in: its file, `.pt` or `.onnx`, and `tokenizer.json`. One that only
//! counts words has `idf.json` in place of the first.

use std::{
    borrow::Cow,
    fs::File,
    io::{self, Read, Seek},
    path::{Path, PathBuf},
};

use zip::ZipArchive;

use crate::Error;

/// The name of the tokenizer's file.
pub const TOKENIZER: &str = "tokenizer.json";

/// The name of the file with the weights of words.
pub const WEIGHTS: &str = "idf.json";

/// Whether `name` is that of a model's file.
fn is_model(name: &str) -> bool {
    let extension = Path::new(name).extension();
    extension.is_some_and(|kind| kind == "pt" || kind == "onnx")
}

/// Writes the model's file, its tokenizer and its weights of words into `dir`, at most `most` bytes, and says how many
/// there are.
///
/// # Errors
///
/// It is no ZIP archive, has no tokenizer, no model although it `needs_model`, or is too large.
pub fn unpack(
    from: impl Read + Seek,
    dir: &Path,
    most: u64,
    needs_model: bool,
) -> Result<u64, Error> {
    let mut archive = ZipArchive::new(from)
        .map_err(|err| Error::model(format!("it is no ZIP archive: {err}")))?;
    // Archives made on a Mac have a copy of each file with what its file system knows of it.
    let names: Vec<String> = archive
        .file_names()
        .filter_map(Result::ok)
        .filter(|name| !name.contains("__MACOSX"))
        .map(Cow::into_owned)
        .collect();
    let mut models = names.iter().filter(|name| is_model(name));
    let model = models.next().filter(|_| models.next().is_none());
    if needs_model && model.is_none() {
        return Err(Error::model(
            "the archive must have one [.pt] or [.onnx] file",
        ));
    }
    let file_name = |name: &str| name.rsplit('/').next().unwrap_or_default().to_owned();
    let called = |wanted: &str| names.iter().find(|name| file_name(name) == wanted);
    let tokenizer = called(TOKENIZER)
        .ok_or_else(|| Error::model(format!("the archive has no [{TOKENIZER}]")))?;
    let model = model.map(|name| {
        let is_onnx = Path::new(name)
            .extension()
            .is_some_and(|kind| kind == "onnx");
        (name, if is_onnx { "model.onnx" } else { "model.pt" })
    });
    let files = [
        model,
        Some((tokenizer, TOKENIZER)),
        called(WEIGHTS).map(|name| (name, WEIGHTS)),
    ];
    let mut left = most;
    for (name, to) in files.into_iter().flatten() {
        let mut entry = archive
            .by_name(name)
            .map_err(|err| Error::model(format!("[{name}] cannot be read: {err}")))?;
        let mut file = File::create(dir.join(to))?;
        let written = io::copy(&mut entry.by_ref().take(left), &mut file)?;
        if entry.read(&mut [0])? > 0 {
            return Err(Error::model(format!("it has more than {most} bytes")));
        }
        file.sync_all()?;
        left -= written;
    }
    Ok(most - left)
}

/// The model's file in `dir`.
#[must_use]
pub fn model_in(dir: &Path) -> PathBuf {
    let onnx = dir.join("model.onnx");
    if onnx.exists() {
        onnx
    } else {
        dir.join("model.pt")
    }
}

#[cfg(test)]
mod tests;

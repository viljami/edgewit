//! Processors that steer the document: `drop` (it is not indexed), `fail` (it fails with a message) and `pipeline`
//! (another stored pipeline runs on it).
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/drop/>
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/fail/>
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/pipeline/>

use super::{Env, Flow, Step};
use crate::{
    error::{ErrorKind, IndexError},
    ingest::{config::Config, document::Document, mustache::Template},
};

#[derive(Debug)]
struct Drop;

/// Parses `drop`, which has no options of its own.
pub fn drop(_config: &mut Config) -> Box<dyn Step> {
    Box::new(Drop)
}

impl Step for Drop {
    fn run(&self, _doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        Ok(Flow::Drop)
    }
}

#[derive(Debug)]
struct Fail {
    message: Template,
}

/// Parses `fail`: `message`, a template.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for a missing message.
pub fn fail(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(Box::new(Fail {
        message: config.template("message")?,
    }))
}

impl Step for Fail {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        Err(IndexError {
            kind: ErrorKind::FailProcessorException,
            ..IndexError::illegal_argument(self.message.render(doc))
        })
    }
}

#[derive(Debug)]
struct Pipeline {
    name: Template,
}

/// Parses `pipeline`: `name`, a template.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for a missing name.
pub fn pipeline(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    Ok(Box::new(Pipeline {
        name: config.template("name")?,
    }))
}

impl Step for Pipeline {
    fn run(&self, doc: &mut Document, env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let name = self.name.render(doc);
        let pipeline = (env.pipelines)(&name).ok_or_else(|| IndexError {
            kind: ErrorKind::IllegalStateException,
            ..IndexError::illegal_argument(format!(
                "Pipeline processor configured for non-existent pipeline [{name}]"
            ))
        })?;
        if env.running.contains(&name) {
            return Err(IndexError {
                kind: ErrorKind::IllegalStateException,
                ..IndexError::illegal_argument(format!("Cycle detected for pipeline: {name}"))
            });
        }
        pipeline.run(&name, doc, env)
    }
}

#[cfg(test)]
mod tests;

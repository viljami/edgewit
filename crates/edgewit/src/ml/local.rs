//! Models that run inside Edgewit (ADR 0342). Registering and deploying one takes a while, so a request is answered with
//! a task ([`jobs`]). The archive of a model comes from its address ([`download`]) and is unpacked below `data_dir`
//! ([`files`]); each node has its own copy, and loads it into memory when it first needs it.

pub(super) mod chunks;
mod download;
mod files;
pub(super) mod jobs;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

pub use files::DIR;

use edgewit_encoder::{
    Encoder, Error, config::Config, lookup::Lookup, ranker::Ranker, sparse::Sparse,
};
use edgewit_ml::{
    Refusal, embedding,
    local::{Content, Function},
    model::{Model, Source, State},
    registry::Registry,
    similarity,
    tensor::Output,
    words,
};
use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use serde_json::Value;
use tokio::sync::Semaphore;

use super::store;
use crate::{config::ml::Ml as Settings, node::Node};

/// How often a node looks for models that it no longer needs.
const CLEANING: Duration = Duration::from_secs(60);

/// What a model is to do.
#[derive(Debug)]
pub enum Work {
    Embed(embedding::Call),
    Compare(similarity::Call),
    Find(words::Call),
}

impl Work {
    /// What `body`, that of a `_predict`, asks of a model with `function`.
    ///
    /// # Errors
    ///
    /// Something is missing, or is nothing that Edgewit has.
    pub fn read(function: Function, body: &Value) -> Result<Self, Refusal> {
        Ok(match function {
            Function::TextEmbedding => Self::Embed(embedding::Call::read(body)?),
            Function::TextSimilarity => Self::Compare(similarity::Call::read(body)?),
            Function::SparseEncoding | Function::SparseTokenize => {
                Self::Find(words::Call::read(body)?)
            }
        })
    }
}

/// The network of a model, for what it does.
#[derive(Debug)]
enum Runner {
    Encoder(Encoder),
    Ranker(Ranker),
    Sparse(Sparse),
    Lookup(Lookup),
}

/// What a model is asked about a text.
#[derive(Debug)]
enum Ask {
    Vector,
    /// How well it answers this question.
    Score(String),
    /// Its words, or their numbers.
    Words {
        is_by_id: bool,
    },
}

impl Ask {
    const fn is_by_id(&self) -> bool {
        matches!(self, Self::Words { is_by_id: true })
    }
}

/// What a model says of a text.
#[derive(Debug)]
enum Said {
    Numbers(Vec<f32>),
    /// Words, from a model that calls them so.
    Words(&'static str, Vec<(String, f32)>),
}

impl Runner {
    fn load(function: Function, dir: &Path, config: &Config, most: usize) -> Result<Self, Error> {
        Ok(match function {
            Function::TextEmbedding => Self::Encoder(Encoder::load(dir, config, most)?),
            Function::TextSimilarity => Self::Ranker(Ranker::load(dir, config, most)?),
            Function::SparseEncoding => Self::Sparse(Sparse::load(dir, config, most)?),
            Function::SparseTokenize => Self::Lookup(Lookup::load(dir, most)?),
        })
    }

    const fn bytes(&self) -> usize {
        match self {
            Self::Encoder(encoder) => encoder.bytes,
            Self::Ranker(ranker) => ranker.bytes,
            Self::Sparse(sparse) => sparse.bytes,
            Self::Lookup(lookup) => lookup.bytes,
        }
    }

    /// What it says of `text`. A model is asked for what it does ([`Work::read`], [`Function::check`]).
    fn run(&self, ask: &Ask, text: &str) -> Result<Said, Error> {
        Ok(match (self, ask) {
            (Self::Encoder(encoder), _) => Said::Numbers(encoder.encode(text)?),
            (Self::Ranker(ranker), Ask::Score(question)) => {
                Said::Numbers(ranker.score(question, text)?)
            }
            (Self::Ranker(ranker), _) => Said::Numbers(ranker.score("", text)?),
            (Self::Sparse(sparse), ask) => {
                Said::Words("output", sparse.words(text, ask.is_by_id())?)
            }
            (Self::Lookup(lookup), ask) => Said::Words("", lookup.words(text, ask.is_by_id())),
        })
    }
}

/// A model in memory.
#[derive(Debug)]
struct Loaded {
    /// What it was made of.
    hash: String,
    config: Config,
    runner: Arc<Runner>,
}

/// The models that run on this node.
#[derive(Debug)]
pub struct Local {
    /// The bytes that all of them may have together.
    most: usize,
    /// Where archives may be on this machine.
    path: Option<PathBuf>,
    repository: String,
    loaded: Mutex<HashMap<String, Loaded>>,
    /// Held while a model is loaded, so that none is loaded twice and all fit.
    loading: tokio::sync::Mutex<()>,
    /// Held while the files of a model are written or removed.
    disk: tokio::sync::Mutex<()>,
    /// The tasks that this node is working on.
    running: Mutex<HashSet<String>>,
    /// One for each processor. Texts wait for one in the order in which they came, so a search does not wait for a long
    /// `_bulk`.
    turns: Semaphore,
    processors: usize,
}

impl Default for Local {
    fn default() -> Self {
        Self::new(&Settings::default())
    }
}

fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why `model`, which came from elsewhere, does not run.
fn unusable(error: &Error) -> Refusal {
    Refusal::bad(match error {
        Error::Memory { .. } => {
            format!("{error}: raise [ml.model_memory_mb], or undeploy another model")
        }
        error => error.to_string(),
    })
}

/// What a model's configuration says about how to run it.
///
/// # Errors
///
/// It asks for something that Edgewit does not have.
fn configured(model_config: Option<&serde_json::Map<String, Value>>) -> Result<Config, Refusal> {
    let config = model_config.cloned().map_or(Value::Null, Value::Object);
    Config::read(&config).map_err(|error| unusable(&error))
}

/// What `model` is made of, and its SHA-256.
///
/// # Errors
///
/// It runs on a server.
pub fn content(model: &Model) -> Result<(&Content, &str), Refusal> {
    let Source::Content(content) = &model.source else {
        return Err(Refusal::bad("This model runs on a server"));
    };
    let hash = content.model_content_hash_value.as_deref();
    Ok((content, hash.unwrap_or_default()))
}

impl Local {
    #[must_use]
    pub fn new(config: &Settings) -> Self {
        let processors = std::thread::available_parallelism().map_or(1, usize::from);
        Self {
            most: config.model_memory_mb.saturating_mul(1 << 20),
            path: config.model_path.clone(),
            repository: config.model_repository.clone(),
            loaded: Mutex::default(),
            loading: tokio::sync::Mutex::default(),
            disk: tokio::sync::Mutex::default(),
            running: Mutex::default(),
            turns: Semaphore::new(processors),
            processors,
        }
    }

    /// Refuses what needs memory for models when there is none.
    fn check_on(&self) -> Result<(), Refusal> {
        if self.most > 0 {
            return Ok(());
        }
        Err(Refusal::status(
            400,
            "Edgewit runs no models itself: set [ml.model_memory_mb] to the memory that they may have, or use \
             [function_name] [remote] with a connector",
        ))
    }

    /// The tasks that this node is working on.
    pub(super) fn running(&self) -> HashSet<String> {
        held(&self.running).clone()
    }

    /// The models that are in memory, with their bytes.
    pub(super) fn sizes(&self) -> HashMap<String, usize> {
        let loaded = held(&self.loaded);
        let sizes = loaded
            .iter()
            .map(|(id, model)| (id.clone(), model.runner.bytes()));
        sizes.collect()
    }

    /// Forgets the models that `registry` no longer has deployed, and so frees their memory.
    pub(super) fn keep(&self, registry: &Registry) {
        held(&self.loaded).retain(|id, _| {
            let model = registry.models.get(id);
            model.is_some_and(|model| model.model_state == State::Deployed)
        });
    }

    fn known(&self, id: &str, hash: &str, config: &Config) -> Option<Arc<Runner>> {
        let loaded = held(&self.loaded);
        let known = loaded.get(id)?;
        (known.hash == hash && known.config == *config).then(|| Arc::clone(&known.runner))
    }

    /// The model `id`, which is loaded first when it is not in memory.
    ///
    /// # Errors
    ///
    /// It cannot be fetched, cannot be used, or does not fit.
    async fn runner(&self, node: &Node, id: &str, model: &Model) -> Result<Arc<Runner>, Refusal> {
        let (content, hash) = content(model)?;
        let config = configured(model.model_config.as_ref())?;
        if let Some(known) = self.known(id, hash, &config) {
            return Ok(known);
        }
        self.check_on()?;
        let _loading = self.loading.lock().await;
        if let Some(known) = self.known(id, hash, &config) {
            return Ok(known);
        }
        let dir = self.unpacked(node, id, (content, hash)).await?;
        let used = {
            let mut loaded = held(&self.loaded);
            loaded.remove(id);
            loaded.values().map(|model| model.runner.bytes()).sum()
        };
        let most = self.most.saturating_sub(used);
        let load = {
            let (function, config) = (content.function, config.clone());
            move || Runner::load(function, &dir, &config, most)
        };
        let runner = Arc::new(blocking(load).await?.map_err(|error| unusable(&error))?);
        let loaded = Loaded {
            hash: hash.to_owned(),
            config,
            runner: Arc::clone(&runner),
        };
        held(&self.loaded).insert(id.to_owned(), loaded);
        Ok(runner)
    }

    /// What the model `id` makes of `work`: an output for each text.
    ///
    /// # Errors
    ///
    /// It cannot be loaded, or the call does not fit it.
    pub async fn call(
        &self,
        node: &Node,
        id: &str,
        model: &Model,
        mut work: Work,
    ) -> Result<Vec<Output>, Refusal> {
        let (ask, texts) = match &mut work {
            Work::Embed(call) => (Ask::Vector, call.prefixed(model.model_config.as_ref())?),
            Work::Compare(call) => (
                Ask::Score(std::mem::take(&mut call.query)),
                std::mem::take(&mut call.texts),
            ),
            Work::Find(call) => (
                Ask::Words {
                    is_by_id: call.is_by_id,
                },
                std::mem::take(&mut call.texts),
            ),
        };
        let ask = Arc::new(ask);
        let runner = self.runner(node, id, model).await?;
        let made = texts.into_iter().map(|text| {
            let (runner, ask) = (Arc::clone(&runner), Arc::clone(&ask));
            async move {
                let _turn = self.turns.acquire().await;
                let made = blocking(move || runner.run(&ask, &text)).await?;
                made.map_err(|error| unusable(&error))
            }
        });
        let made: Vec<Said> = stream::iter(made)
            .buffered(self.processors)
            .try_collect()
            .await?;
        let output = |said| match (said, &work) {
            (Said::Words(name, words), _) => words::output(name, words),
            (Said::Numbers(numbers), Work::Embed(call)) => call.output(&numbers),
            (Said::Numbers(numbers), _) => similarity::output(&numbers),
        };
        Ok(made.into_iter().map(output).collect())
    }
}

/// Runs `work`, which takes a while, beside the requests.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Refusal> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|_| Refusal::status(500, "the model failed"))
}

/// Frees the memory and the disk of models that are no longer deployed or no longer there: another node made that
/// change.
pub async fn cleaner(node: Arc<Node>) {
    let local = &node.ml.local;
    if local.most == 0 {
        return;
    }
    let mut tick = tokio::time::interval(CLEANING);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        clean(&node).await;
    }
}

async fn clean(node: &Arc<Node>) {
    // Files that are being written belong to a model that is not known yet.
    let Ok(_disk) = node.ml.local.disk.try_lock() else {
        return;
    };
    let data_dir = node.data_dir.clone();
    let registry = blocking(move || {
        let registry = store::load(&data_dir)?;
        files::remove_unknown(&data_dir, &registry)?;
        Ok::<_, std::io::Error>(registry)
    });
    match registry.await {
        Ok(Ok(registry)) => {
            node.ml.local.keep(&registry);
            node.ml.limits.keep(&registry);
        }
        Ok(Err(err)) => tracing::warn!("models that are gone cannot be removed: {err}"),
        Err(_) => {}
    }
}

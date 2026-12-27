//! BERT and its relatives: from the numbers of a text's pieces to a vector for each piece, which knows of the others.
//!
//! Each piece starts as its own vector and that of its place. Then come the layers: in each, a piece looks at all others
//! (attention), takes from those that fit, and is worked over alone.
//! <https://arxiv.org/abs/1810.04805>

pub mod math;
mod names;

use ndarray::{Array1, Array2, ArrayView2, Axis, Slice};

use self::{
    math::{bend, fraction, softmax},
    names::{FAMILIES, Family},
};
use crate::{
    Error,
    config::Config,
    weights::{Activation, Weights},
};

/// The most layers that a text may pass through. The largest relatives of BERT have 24.
const MOST_ROUNDS: usize = 128;

/// The numbers of each vector, multiplied and moved.
#[derive(Debug)]
pub struct Linear {
    weight: Array2<f32>,
    bias: Array1<f32>,
}

impl Linear {
    /// Takes the one called `name` from `weights`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn read(weights: &mut Weights, name: &str) -> Result<Self, Error> {
        let weight = weights.matrix(&format!("{name}.weight"))?;
        let bias = weights.vector(&format!("{name}.bias"))?;
        if weight.ncols() != bias.len() {
            return Err(Error::model(format!("the sizes in [{name}] differ")));
        }
        Ok(Self { weight, bias })
    }

    /// The numbers that go in.
    #[must_use]
    pub fn inputs(&self) -> usize {
        self.weight.nrows()
    }

    /// The numbers that come out.
    #[must_use]
    pub fn outputs(&self) -> usize {
        self.bias.len()
    }

    /// Whether it takes vectors with `width` numbers, and `next` takes its own.
    #[must_use]
    pub fn joins(&self, width: usize, next: &Self) -> bool {
        self.inputs() == width && self.outputs() == next.inputs()
    }

    #[must_use]
    pub fn apply(&self, vectors: &ArrayView2<f32>) -> Array2<f32> {
        vectors.dot(&self.weight) + &self.bias
    }
}

/// Brings the numbers of each vector to the same scale.
#[derive(Debug)]
pub struct Norm {
    weight: Array1<f32>,
    bias: Array1<f32>,
    epsilon: f32,
}

impl Norm {
    /// Takes the one called `name` from `weights`.
    ///
    /// # Errors
    ///
    /// It is not there.
    pub fn read(weights: &mut Weights, name: &str, epsilon: f32) -> Result<Self, Error> {
        Ok(Self {
            weight: weights.vector(&format!("{name}.weight"))?,
            bias: weights.vector(&format!("{name}.bias"))?,
            epsilon,
        })
    }

    /// Whether it takes vectors with `width` numbers.
    #[must_use]
    pub fn fits(&self, width: usize) -> bool {
        self.weight.len() == width && self.bias.len() == width
    }

    pub fn apply(&self, vectors: &mut Array2<f32>) {
        for mut row in vectors.rows_mut() {
            let count = fraction(row.len());
            let mean = row.sum() / count;
            row.mapv_inplace(|x| x - mean);
            let scale = 1.0 / (row.dot(&row) / count + self.epsilon).sqrt();
            row.mapv_inplace(|x| x * scale);
            row *= &self.weight;
            row += &self.bias;
        }
    }
}

/// The columns of `all` that belong to one head.
fn own(all: &Array2<f32>, part: Slice) -> ArrayView2<'_, f32> {
    all.slice_axis(Axis(1), part)
}

#[derive(Debug)]
struct Layer {
    query: Linear,
    key: Linear,
    value: Linear,
    together: Linear,
    first_norm: Norm,
    up: Linear,
    down: Linear,
    second_norm: Norm,
}

impl Layer {
    fn read(
        weights: &mut Weights,
        family: &Family,
        name: &str,
        epsilon: f32,
    ) -> Result<Self, Error> {
        let mut linear = |part: &str| Linear::read(weights, &format!("{name}.{part}"));
        let [query, key, value, together, up, down] = [
            linear(family.query)?,
            linear(family.key)?,
            linear(family.value)?,
            linear(family.together)?,
            linear(family.up)?,
            linear(family.down)?,
        ];
        let mut norm = |part: &str| Norm::read(weights, &format!("{name}.{part}"), epsilon);
        Ok(Self {
            first_norm: norm(family.first_norm)?,
            second_norm: norm(family.second_norm)?,
            query,
            key,
            value,
            together,
            up,
            down,
        })
    }

    /// Whether every part takes and gives vectors with `width` numbers.
    fn fits(&self, width: usize) -> bool {
        let is_square = |part: &Linear| part.weight.dim() == (width, width);
        [&self.query, &self.key, &self.value, &self.together]
            .into_iter()
            .all(is_square)
            && self.up.inputs() == width
            && self.down.weight.dim() == (self.up.bias.len(), width)
            && self.first_norm.fits(width)
            && self.second_norm.fits(width)
    }

    /// What each piece takes from the others. `nearness` is what each head adds for how far apart two are.
    fn attend(
        &self,
        vectors: &Array2<f32>,
        heads: usize,
        nearness: Option<&[Array2<f32>]>,
    ) -> Array2<f32> {
        let mut query = self.query.apply(&vectors.view());
        let key = self.key.apply(&vectors.view());
        let value = self.value.apply(&vectors.view());
        let width = vectors.ncols() / heads;
        query *= 1.0 / fraction(width).sqrt();
        let mut taken = Array2::zeros(vectors.dim());
        for head in 0..heads {
            let part = Slice::from(head * width..(head + 1) * width);
            let mut shares = own(&query, part).dot(&own(&key, part).t());
            if let Some(nearness) = nearness {
                shares += &nearness[head];
            }
            shares.rows_mut().into_iter().for_each(softmax);
            let answer = shares.dot(&own(&value, part));
            taken.slice_axis_mut(Axis(1), part).assign(&answer);
        }
        self.together.apply(&taken.view())
    }
}

/// A model without what makes one vector of a text.
#[derive(Debug)]
pub struct Network {
    /// A vector for each piece of the vocabulary.
    pub words: Array2<f32>,
    places: Array2<f32>,
    /// The place of the first piece.
    first_place: usize,
    /// What is added to the pieces of each kind of text. A single text is of the first one.
    kinds: Option<Array2<f32>>,
    norm: Norm,
    /// What makes the vectors wider, when the vocabulary has narrow ones.
    widen: Option<Linear>,
    /// What each head thinks of two pieces that are so far apart.
    distances: Option<Array2<f32>>,
    layers: Vec<Layer>,
    /// How often one passes through all layers.
    rounds: usize,
    heads: usize,
    activation: Activation,
}

impl Network {
    /// Takes the parts of a model from `weights`, whose names have `prefix` before them.
    ///
    /// # Errors
    ///
    /// It is no relative of BERT that Edgewit knows, or its parts do not fit together.
    pub fn read(weights: &mut Weights, prefix: &str, config: &Config) -> Result<Self, Error> {
        let name = |part: &str| format!("{prefix}{part}");
        let first = |family: &Family| format!("{prefix}{}0.{}.bias", family.layers, family.query);
        let family = FAMILIES
            .iter()
            .find(|family| weights.has(&first(family)))
            .ok_or_else(|| {
                Error::model("Edgewit runs BERT, RoBERTa, DistilBERT, MPNet, ALBERT and ELECTRA")
            })?;
        let epsilon = epsilon(weights, config);
        let mut layers = Vec::new();
        while weights.has(&format!(
            "{prefix}{}{}.{}.bias",
            family.layers,
            layers.len(),
            family.query
        )) {
            let name = format!("{prefix}{}{}", family.layers, layers.len());
            layers.push(Layer::read(weights, family, &name, epsilon)?);
        }
        let distances = name("encoder.relative_attention_bias.weight");
        let distances = weights
            .has(&distances)
            .then(|| weights.table(&distances))
            .transpose()?;
        let kinds = name("embeddings.token_type_embeddings.weight");
        let kinds = weights
            .has(&kinds)
            .then(|| weights.table(&kinds))
            .transpose()?;
        let mut widen = None;
        for part in ["embeddings_project", "encoder.embedding_hidden_mapping_in"] {
            if weights.has(&name(&format!("{part}.bias"))) {
                widen = Some(Linear::read(weights, &name(part))?);
            }
        }
        // `RoBERTa` and `MPNet` count places from the one after padding, which is number 1.
        let is_roberta = kinds.as_ref().is_some_and(|kinds| kinds.nrows() == 1);
        let network = Self {
            words: weights.table(&name("embeddings.word_embeddings.weight"))?,
            places: weights.table(&name("embeddings.position_embeddings.weight"))?,
            first_place: if is_roberta || distances.is_some() {
                2
            } else {
                0
            },
            kinds: kinds.filter(|kinds| kinds.nrows() > 0),
            norm: Norm::read(weights, &name("embeddings.LayerNorm"), epsilon)?,
            rounds: if family.is_shared {
                config.layers.unwrap_or(weights.layers).max(1)
            } else {
                1
            },
            heads: heads(
                weights,
                config,
                distances.as_ref(),
                layers[0].query.inputs(),
            )?,
            activation: activation(weights, config),
            widen,
            distances,
            layers,
        };
        network.check()?;
        Ok(network)
    }

    /// Refuses a model whose parts do not fit together.
    fn check(&self) -> Result<(), Error> {
        let narrow = self.words.ncols();
        let width = self.width();
        let fits = self.places.ncols() == narrow
            && self
                .kinds
                .as_ref()
                .is_none_or(|kinds| kinds.ncols() == narrow)
            && self.norm.fits(narrow)
            && self.widen.as_ref().map_or(narrow, |widen| widen.bias.len()) == width
            && self
                .widen
                .as_ref()
                .is_none_or(|widen| widen.inputs() == narrow)
            && self.places.nrows() > self.first_place
            && self.rounds <= MOST_ROUNDS
            && self
                .distances
                .as_ref()
                .is_none_or(|table| table.ncols() == self.heads && table.nrows() >= 4)
            && self.layers.iter().all(|layer| layer.fits(width));
        if fits { Ok(()) } else { Err(Error::misfit()) }
    }

    /// The numbers of each vector.
    #[must_use]
    pub fn width(&self) -> usize {
        self.layers[0].query.inputs()
    }

    /// The most pieces that a text may have.
    #[must_use]
    pub fn most(&self) -> usize {
        self.places.nrows() - self.first_place
    }

    /// Whether the model knows `pieces`, and takes so many.
    #[must_use]
    pub fn takes(&self, pieces: &[u32]) -> bool {
        let known = self.words.nrows();
        (1..=self.most()).contains(&pieces.len())
            && pieces.iter().all(|piece| (*piece as usize) < known)
    }

    /// A vector for each of `pieces`, which the model [`takes`](Self::takes). `kinds` says what kind of text each is of;
    /// without it, all are of the first.
    #[must_use]
    pub fn run(&self, pieces: &[u32], kinds: &[usize]) -> Array2<f32> {
        let rows: Vec<usize> = pieces.iter().map(|id| *id as usize).collect();
        let mut vectors = self.words.select(Axis(0), &rows);
        let places = Slice::from(self.first_place..self.first_place + rows.len());
        vectors += &self.places.slice_axis(Axis(0), places);
        if let Some(table) = &self.kinds {
            let last = table.nrows() - 1;
            for (at, mut vector) in vectors.rows_mut().into_iter().enumerate() {
                vector += &table.row(kinds.get(at).map_or(0, |kind| last.min(*kind)));
            }
        }
        self.norm.apply(&mut vectors);
        if let Some(widen) = &self.widen {
            vectors = widen.apply(&vectors.view());
        }
        let nearness = self
            .distances
            .as_ref()
            .map(|table| nearness(table, rows.len()));
        for layer in (0..self.rounds).flat_map(|_| &self.layers) {
            vectors += &layer.attend(&vectors, self.heads, nearness.as_deref());
            layer.first_norm.apply(&mut vectors);
            let mut wide = layer.up.apply(&vectors.view());
            bend(&mut wide, self.activation);
            vectors += &layer.down.apply(&wide.view());
            layer.second_norm.apply(&mut vectors);
        }
        vectors
    }
}

/// What keeps a model's norms from dividing by zero.
#[must_use]
pub fn epsilon(weights: &Weights, config: &Config) -> f32 {
    weights.epsilon.or(config.epsilon).unwrap_or(1e-12)
}

/// How a model bends its numbers.
#[must_use]
pub fn activation(weights: &Weights, config: &Config) -> Activation {
    let known = weights.activation.or(config.activation);
    known.unwrap_or(Activation::Gelu)
}

/// The heads that attention has, whose vectors have `width` numbers together: what the file's code says, or its
/// configuration.
fn heads(
    weights: &Weights,
    config: &Config,
    distances: Option<&Array2<f32>>,
    width: usize,
) -> Result<usize, Error> {
    let of_pairs = weights
        .pairs
        .iter()
        .find(|(heads, each)| *each > 1 && heads.checked_mul(*each) == Some(width))
        .map(|(heads, _)| *heads);
    distances
        .map(Array2::ncols)
        .or(of_pairs)
        .or(config.heads)
        .filter(|heads| *heads > 0 && width.is_multiple_of(*heads))
        .ok_or_else(|| {
            Error::model(
                "it does not say how many attention heads it has: put [num_attention_heads] into [all_config]",
            )
        })
}

/// What each head adds for how far apart two of `count` pieces are, by the `table` of `MPNet`: a row for each distance, and
/// for long ones a row for several.
fn nearness(table: &Array2<f32>, count: usize) -> Vec<Array2<f32>> {
    let row = |from: usize, to: usize| bucket(from, to, table.nrows());
    table
        .columns()
        .into_iter()
        .map(|head| Array2::from_shape_fn((count, count), |(from, to)| head[row(from, to)]))
        .collect()
}

/// The row for the distance between two places, of `count`: half of them for each direction, and of those, half for a
/// distance each and half for ranges that grow up to 128.
fn bucket(from: usize, to: usize, count: usize) -> usize {
    const FARTHEST: f32 = 128.0;
    let half = count / 2;
    let each = half / 2;
    let distance = from.abs_diff(to);
    let own = if (..each).contains(&distance) {
        distance
    } else {
        let share = (fraction(distance) / fraction(each)).ln() / (FARTHEST / fraction(each)).ln();
        let step = share * fraction(half - each);
        let steps = (1..half - each).filter(|at| fraction(*at) <= step).count();
        each + steps
    };
    if to > from { half + own } else { own }
}

#[cfg(test)]
mod tests;

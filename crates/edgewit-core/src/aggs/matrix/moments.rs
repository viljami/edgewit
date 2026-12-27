//! The running statistics of `matrix_stats`, added up in the order OpenSearch does, so that they round as its do.

/// What the rows seen so far add up to, each with a number for every field.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Moments {
    pub count: u64,
    fields: Vec<Field>,
    /// The sum of the products of the deviations of each two fields: of the first with those after it, then of the second.
    products: Vec<f64>,
}

/// The sums of one field.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Field {
    sum: f64,
    mean: f64,
    /// The sums of the squares, the cubes and the fourth powers of the deviations.
    squares: f64,
    cubes: f64,
    fourths: f64,
}

/// How the numbers of a field lie.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spread {
    pub mean: f64,
    pub variance: f64,
    pub skewness: f64,
    pub kurtosis: f64,
}

impl Moments {
    /// The bytes that `fields` fields take.
    pub fn size(fields: usize) -> usize {
        fields * size_of::<Field>() + pairs(fields) * size_of::<f64>()
    }

    /// Adds a row.
    pub fn add(&mut self, row: &[f64]) {
        if self.count == 0 {
            self.fields = vec![Field::default(); row.len()];
            self.products = vec![0.0; pairs(row.len())];
        }
        self.count += 1;
        let n = float(self.count);
        let add = |(field, value): (&mut Field, &f64)| field.add(*value, n);
        let deltas: Vec<f64> = self.fields.iter_mut().zip(row).map(add).collect();
        if self.count > 1 {
            let part = 1.0 / (n * (n - 1.0));
            self.each_two(|product, [one, other]| *product += part * deltas[one] * deltas[other]);
        }
    }

    /// Adds the rows of another shard, of the same fields.
    pub fn merge(&mut self, other: &Self) {
        let [ours, theirs] = [float(self.count), float(other.count)];
        self.count += other.count;
        let all = float(self.count);
        let fields = self.fields.iter_mut().zip(&other.fields);
        let deltas: Vec<f64> = fields
            .map(|(field, more)| field.merge(more, [ours, theirs, all]))
            .collect();
        let part = ours * theirs / all;
        let mut products = other.products.iter();
        self.each_two(|product, [one, other]| {
            let theirs = products.next().unwrap_or(&0.0);
            *product += theirs + part * deltas[one] * deltas[other];
        });
    }

    /// Runs `change` on the product of each two fields.
    fn each_two(&mut self, mut change: impl FnMut(&mut f64, [usize; 2])) {
        let count = self.fields.len();
        let two = (0..count).flat_map(|one| (one + 1..count).map(move |other| [one, other]));
        for (product, two) in self.products.iter_mut().zip(two) {
            change(product, two);
        }
    }

    /// Those of the field at `at`.
    pub fn spread(&self, at: usize) -> Spread {
        let n = float(self.count);
        let field = &self.fields[at];
        Spread {
            mean: field.mean,
            variance: field.squares / (n - 1.0),
            skewness: n.sqrt() * field.cubes / field.squares.powf(1.5),
            kurtosis: n * field.fourths / (field.squares * field.squares),
        }
    }

    pub fn covariance(&self, one: usize, other: usize) -> f64 {
        if one == other {
            return self.spread(one).variance;
        }
        let (first, second) = (one.min(other), one.max(other));
        let after = self.fields.len() - first;
        let product = self.products[pairs(self.fields.len()) - pairs(after) + second - first - 1];
        product / (float(self.count) - 1.0)
    }

    pub fn correlation(&self, one: usize, other: usize) -> f64 {
        if one == other {
            return 1.0;
        }
        let [first, second] = [one.min(other), one.max(other)].map(|at| self.spread(at).variance);
        if first == 0.0 || second == 0.0 {
            return f64::NAN;
        }
        self.covariance(one, other) / (first.sqrt() * second.sqrt())
    }
}

impl Field {
    /// Adds the number of the `n`th row, and gives how far it is from the sum of all, for the products.
    fn add(&mut self, value: f64, n: f64) -> f64 {
        self.sum += value;
        let delta = value * n - self.sum;
        if n < 2.0 {
            self.mean = value;
            return delta;
        }
        let apart = value - self.mean;
        let step = apart / n;
        let square = apart * step * (n - 1.0);
        let (squares, cubes) = (self.squares, self.cubes);
        self.mean += step;
        self.squares += square;
        self.cubes += square * step * (n - 2.0) - 3.0 * step * squares;
        let steps = step * step;
        self.fourths +=
            square * steps * (n * n - 3.0 * n + 3.0) + 6.0 * steps * squares - 4.0 * step * cubes;
        delta
    }

    /// Adds `other`, and gives how far the means are apart, for the products. The counts are of these, those and all.
    fn merge(&mut self, other: &Self, [ours, theirs, all]: [f64; 3]) -> f64 {
        let delta = other.sum / theirs - self.sum / ours;
        let apart = other.mean - self.mean;
        let (second, third) = (apart * apart, apart * (apart * apart));
        let fourth = second * second;
        let more = all * all;
        let (our_squares, their_squares) = (ours * ours, theirs * theirs);
        self.fourths = self.fourths
            + other.fourths
            + fourth * ours * theirs * (our_squares - ours * theirs + their_squares) / (more * all)
            + 6.0 * second * (our_squares * other.squares + their_squares * self.squares) / more
            + 4.0 * apart * (ours * other.cubes - theirs * self.cubes) / all;
        self.cubes = self.cubes
            + other.cubes
            + third * ours * theirs * (ours - theirs) / more
            + 3.0 * apart * (ours * other.squares - theirs * self.squares) / all;
        self.squares = self.squares + other.squares + second * ours * theirs / all;
        self.mean = (ours * self.mean + theirs * other.mean) / (ours + theirs);
        self.sum += other.sum;
        delta
    }
}

/// How many pairs `count` fields make.
const fn pairs(count: usize) -> usize {
    count * count.saturating_sub(1) / 2
}

fn float(count: u64) -> f64 {
    super::super::values::to_f64(i64::try_from(count).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests;

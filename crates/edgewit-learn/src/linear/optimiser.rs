//! How far the weights go at each step, by the rules that OpenSearch offers, with the formulas of the Tribuo library that
//! it uses.

/// How the rate of plain steps falls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decay {
    None,
    Linear,
    Root,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Rule {
    /// Each weight slows down by how much it has moved.
    AdaGrad {
        rate: f64,
        epsilon: f64,
    },
    AdaDelta {
        rho: f64,
        epsilon: f64,
    },
    Adam {
        rate: f64,
        first: f64,
        second: f64,
        epsilon: f64,
    },
    RmsProp {
        rate: f64,
        rho: f64,
        epsilon: f64,
        decay: f64,
    },
    Steps {
        rate: f64,
        momentum: f64,
        /// Whether to look ahead (Nesterov).
        ahead: bool,
        decay: Decay,
    },
}

/// What a step makes of a change, with the two numbers that are remembered about its weight.
type Turn = dyn Fn(&mut (f64, f64), f64) -> f64;

/// A rule at work.
pub struct Optimiser {
    rule: Rule,
    /// How many steps were made, this one included.
    steps: i32,
    /// What the rule remembers about each weight: two numbers.
    memory: Vec<Vec<(f64, f64)>>,
}

impl Optimiser {
    pub fn new(rule: Rule, outputs: usize, width: usize) -> Self {
        Self {
            rule,
            steps: 0,
            memory: vec![vec![(0.0, 0.0); width]; outputs],
        }
    }

    /// Turns `changes`, what rows that count `weight` say about the weights of each output, into the step that they make.
    pub fn step(&mut self, changes: &mut [Vec<f64>], weight: f64) {
        self.steps = self.steps.saturating_add(1);
        let turn = self.turn(weight);
        let memory = self.memory.iter_mut().flatten();
        for (known, change) in memory.zip(changes.iter_mut().flatten()) {
            *change = turn(known, *change);
        }
    }

    /// What this step makes of a change, with what is remembered about its weight.
    fn turn(&self, weight: f64) -> Box<Turn> {
        let steps = f64::from(self.steps);
        match self.rule {
            Rule::AdaGrad { rate, epsilon } => Box::new(move |(sum, _), change| {
                *sum += weight * weight * change * change;
                change * (weight * rate / (epsilon + sum.sqrt()))
            }),
            Rule::AdaDelta { rho, epsilon } => Box::new(move |(changes, moves), change| {
                *changes *= rho;
                *changes += change * change * (1.0 - rho);
                let moved =
                    change * (*moves + epsilon).sqrt() * (1.0 / (*changes + epsilon).sqrt());
                *moves *= rho;
                *moves += moved * moved * (1.0 - rho);
                moved
            }),
            Rule::Adam {
                rate,
                first,
                second,
                epsilon,
            } => {
                let rate = rate * (1.0 - second.powf(steps)).sqrt() / (1.0 - first.powf(steps));
                Box::new(move |(mean, square), change| {
                    *mean *= first;
                    *mean += change * (1.0 - first);
                    *square *= second;
                    *square += change * change * (1.0 - second);
                    // Adam as it was published divides here. The library multiplies, and so do the models of OpenSearch.
                    *mean * rate * (square.sqrt() + epsilon)
                })
            }
            Rule::RmsProp {
                rate,
                rho,
                epsilon,
                decay,
            } => {
                let rate = rate / (1.0 + decay * (steps - 1.0));
                Box::new(move |(square, _), change| {
                    *square = *square * rho + (1.0 - rho) * change * change;
                    change * (weight * rate / (epsilon + square.sqrt()))
                })
            }
            Rule::Steps {
                rate,
                momentum,
                ahead,
                decay,
            } => {
                let rate = match decay {
                    Decay::None => rate,
                    Decay::Linear => rate / steps,
                    Decay::Root => rate / steps.sqrt(),
                };
                Box::new(move |(speed, _), change| {
                    *speed *= momentum;
                    *speed += change;
                    let along = *speed * rate * weight;
                    if ahead {
                        change * (weight * rate) + along * momentum
                    } else {
                        along
                    }
                })
            }
        }
    }
}

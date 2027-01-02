//! Finds what is unusual in a stream of numbers, and says how it goes on, as OpenSearch's anomaly detection and
//! forecasting do.
//!
//! A port of the parts of [Random Cut Forest] by Amazon (Apache-2.0) that OpenSearch uses, for the same scores from the
//! same rows and seed.
//!
//! [Random Cut Forest]: https://github.com/aws/random-cut-forest-by-aws

mod blame;
mod bounds;
mod caster;
mod cut;
mod detector;
mod deviation;
mod forest;
mod judge;
mod numbers;
mod points;
mod random;
mod sampler;
mod scaling;
mod stream;
mod threshold;
mod tree;
mod visit;

pub use caster::{Cast, Caster, Ranges};
pub use detector::{Anomaly, Detector, Said, Settings};
pub use forest::{Forest, Plan};
pub use judge::Ignored;
pub use random::Random;
pub use stream::Fill;

//! How many searches may be stopped: a bucket that holds a number of tokens and is filled again over time, or with every
//! search that is done.

/// A bucket of tokens. Each search that is stopped takes one.
#[derive(Debug, Default)]
pub struct Bucket {
    tokens: f64,
    /// The time, or the number of searches, up to which it was filled.
    at: f64,
    /// How much each step of time adds, and how much it holds: a new bucket, or one with other limits, is full.
    limits: Option<(f64, f64)>,
}

impl Bucket {
    /// Takes a token at `now` out of the bucket, which holds up to `burst` and gets `rate` in each step of time. Whether
    /// there was one.
    pub fn take(&mut self, now: f64, rate: f64, burst: f64) -> bool {
        let limits = Some((rate, burst));
        if self.limits == limits {
            self.tokens = (self.tokens + (now - self.at) * rate).min(burst);
        } else {
            self.tokens = burst;
            self.limits = limits;
        }
        self.at = now;
        let has_one = self.tokens >= 1.0;
        if has_one {
            self.tokens -= 1.0;
        }
        has_one
    }
}

#[cfg(test)]
mod tests;

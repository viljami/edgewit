/// How many data points were not stored, and why the first of them was not.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Tally {
    pub rejected: u64,
    pub why: String,
}

impl Tally {
    pub fn reject(&mut self, why: &str) {
        if self.rejected == 0 {
            why.clone_into(&mut self.why);
        }
        self.rejected += 1;
    }
}

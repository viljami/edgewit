//! The components of an analyzer in the order a text goes through them: char filters, one tokenizer, token filters.

use super::{
    MAX_TERM_BYTES,
    budget::{Budget, MAX_BYTES, PLACED, cost},
    char_filter::CharFilter,
    filter::Filter,
    offsets::Filtered,
    refusal::Refusal,
    token::Tokens,
    tokenizer::Tokenizer,
};

/// A component and the name an index or a request has for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component<T> {
    pub name: String,
    pub part: T,
}

impl<T> Component<T> {
    pub fn new(name: impl Into<String>, part: T) -> Self {
        Self {
            name: name.into(),
            part,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub char_filters: Vec<Component<CharFilter>>,
    pub tokenizer: Component<Tokenizer>,
    pub filters: Vec<Component<Filter>>,
}

impl Chain {
    /// The tokens of `text`.
    #[must_use]
    pub fn run<'a>(&self, text: &'a str) -> Tokens<'a> {
        let mut tokens = self.tokenize(text, |_| {});
        for filter in &self.filters {
            filter.part.apply(&mut tokens);
        }
        tokens
    }

    /// The tokens of `text` before the token filters. `seen` gets the text after each char filter.
    pub fn tokenize<'a>(&self, text: &'a str, mut seen: impl FnMut(&str)) -> Tokens<'a> {
        if self.char_filters.is_empty() {
            let mut budget = Budget::default();
            let list = self.tokenizer.part.tokenize(text, &mut budget);
            return Tokens {
                text,
                end: count(&list),
                list,
                end_offset: text.len(),
                reads: self.tokenizer.part.reads(),
                flat: false,
                budget,
                refused: None,
                cut: false,
            };
        }
        let mut filtered = Filtered::new(text);
        for filter in &self.char_filters {
            filter.part.apply(&mut filtered);
            seen(&filtered.text);
        }
        let mut budget = filtered.budget.clone();
        let mut list = self.tokenizer.part.tokenize(&filtered.text, &mut budget);
        let offset = filtered.offsets();
        for token in &mut list {
            token.start = offset(token.start);
            // Characters that a filter took out can put the end before the start.
            token.end = offset(token.end).max(token.start);
        }
        Tokens {
            text,
            end: count(&list),
            list,
            end_offset: offset(filtered.text.len()),
            reads: self.tokenizer.part.reads(),
            flat: false,
            budget,
            refused: None,
            cut: false,
        }
    }

    /// Whether a text of `bytes` can have a token that is too long, or tokens that take too much together. Few texts
    /// can, so the others need not be analyzed to know.
    #[must_use]
    pub fn may_be_too_long(&self, bytes: usize) -> bool {
        let (mut text, mut spent) = (bytes, 0_usize);
        for filter in self.char_filters.iter().filter(|part| part.part.spends()) {
            spent = spent.saturating_add(cost(text, 0));
            text = filter.part.longest(text);
            spent = spent.saturating_add(text.saturating_mul(PLACED));
        }
        spent = spent.saturating_add(self.tokenizer.part.spends(text));
        let mut tokens = self.tokenizer.part.size(text);
        for filter in &self.filters {
            let (grown, spends) = filter.part.grows(tokens);
            tokens = grown;
            if spends {
                spent = spent
                    .saturating_add(cost(tokens.count, 0))
                    .saturating_add(tokens.bytes);
            }
        }
        // Another case or a stem of a word can take a few times more bytes.
        tokens.longest > MAX_TERM_BYTES / 4 || spent > MAX_BYTES
    }

    /// Whether there are texts that a filter refuses.
    #[must_use]
    pub fn refuses(&self) -> bool {
        self.filters.iter().any(|filter| filter.part.refuses())
    }

    /// The chain as it reads the rules of a synonym filter after it: without the synonyms of the ones before.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a filter that makes more words of one.
    pub fn for_synonyms(&self) -> Result<Self, Refusal> {
        let mut chain = self.clone();
        chain.filters = self
            .filters
            .iter()
            .map(|filter| {
                Ok(filter
                    .part
                    .for_synonyms(&filter.name)?
                    .map(|part| (filter, part)))
            })
            .filter_map(Result::transpose)
            .map(|found| found.map(|(filter, part)| Component::new(filter.name.clone(), part)))
            .collect::<Result<_, Refusal>>()?;
        Ok(chain)
    }

    /// `pattern`, such as `query_string`'s `Wor*`, in the letters of the tokens: through the components that only change
    /// letters.
    #[must_use]
    pub fn normalize(&self, pattern: &str) -> String {
        let mut filtered = Filtered::new(pattern);
        for filter in &self.char_filters {
            if filter.part.normalizes() {
                filter.part.apply(&mut filtered);
            }
        }
        self.filters
            .iter()
            .filter(|filter| filter.part.normalizes())
            .fold(filtered.text, |text, filter| filter.part.change(&text))
    }
}

fn count<T>(list: &[T]) -> u32 {
    u32::try_from(list.len()).unwrap_or(u32::MAX)
}

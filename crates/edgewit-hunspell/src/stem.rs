//! The stems of a word: the words of the dictionary that become it with an affix or several, after Lucene's `Stemmer`.

use crate::{
    Dictionary,
    affixes::{Affixes, Kind, Rule, RuleId, Table},
    case::{self, Case, units},
    sharp,
    words::Form,
};

/// `'`
const APOSTROPHE: u16 = 0x27;

/// So many prefixes are taken off a word at most. Lucene has no limit when the dictionary allows two, and ends in a
/// stack overflow when a prefix leaves the word as long as it was.
const MOST_PREFIXES: usize = 5;

/// The affixes that were taken off a word so far, the outer ones first. A word has two suffixes at
/// most.
#[derive(Debug, Clone, Copy, Default)]
struct Taken {
    outer_prefix: Option<RuleId>,
    inner_prefix: Option<RuleId>,
    suffix: Option<RuleId>,
    /// How many prefixes were taken off. All after the first are `inner_prefix`, one after the other.
    prefixes: usize,
}

impl Taken {
    /// The last prefix that was taken off.
    fn prefix(self) -> Option<RuleId> {
        self.inner_prefix.or(self.outer_prefix)
    }
}

impl Dictionary {
    /// The stems of `word`, in the order in which Lucene finds them; none for a word that is not in the dictionary. With
    /// `once` each stem comes once.
    #[must_use]
    pub fn stems(&self, word: &str, once: bool) -> Vec<String> {
        let mut stems = Vec::new();
        let word = self.affixes.clean(&units(word));
        if !word.is_empty() {
            self.find(&word, &mut stems);
            for variant in self.variants(&word) {
                self.find(&variant, &mut stems);
            }
        }
        if once {
            let mut seen: Vec<Vec<u16>> = Vec::new();
            stems.retain(|stem| {
                let mut stem = stem.clone();
                if self.affixes.ignore_case {
                    for unit in &mut stem {
                        *unit = case::lower(*unit);
                    }
                }
                let is_new = !seen.contains(&stem);
                if is_new {
                    seen.push(stem);
                }
                is_new
            });
        }
        stems
            .iter()
            .map(|stem| String::from_utf16_lossy(stem))
            .collect()
    }

    /// The other ways in which a dictionary can have a word that is in capitals, or begins with one.
    fn variants(&self, word: &[u16]) -> Vec<Vec<u16>> {
        let affixes = &self.affixes;
        if affixes.ignore_case || case::is_small(word[0]) {
            return Vec::new();
        }
        let case = Case::of(word);
        if !matches!(case, Case::Upper | Case::Title) {
            return Vec::new();
        }
        let mut variants = Vec::new();
        let sharp = affixes.directives.sharp_s && case == Case::Upper;
        let mut title = word.to_vec();
        if case == Case::Upper {
            for unit in &mut title[1..] {
                *unit = affixes.fold(*unit);
            }
            variants.extend(after_apostrophe(&title));
            variants.push(title.clone());
            if sharp {
                variants.extend(sharp::variants(&title));
            }
        }
        if word[0] == case::DOTTED_I && !affixes.directives.is_turkic() {
            return variants;
        }
        title[0] = affixes.fold(title[0]);
        variants.push(title.clone());
        if sharp {
            variants.extend(sharp::variants(&title));
        }
        variants
    }

    /// Adds the stems of `word` as it is written to `stems`.
    fn find(&self, word: &[u16], stems: &mut Vec<Vec<u16>>) {
        let directives = &self.affixes.directives;
        for form in self.words.forms(word) {
            if !self.has(*form, directives.needs_affix)
                && !self.has(*form, directives.only_in_compound)
            {
                stems.push(self.stem(word, *form));
            }
        }
        self.take_affixes(word, true, Taken::default(), stems);
    }

    fn has(&self, form: Form, flag: u16) -> bool {
        self.affixes.sets.has(form.flags, flag)
    }

    /// What the dictionary has as the stem of `word`.
    fn stem(&self, word: &[u16], form: Form) -> Vec<u16> {
        let stem = self.words.given_stem(form).unwrap_or(word);
        match &self.affixes.directives.output {
            Some(conversions) => conversions.apply(stem),
            None => stem.to_vec(),
        }
    }

    /// Takes each affix off `word` that it can have after those in `taken`.
    fn take_affixes(&self, word: &[u16], prefixes: bool, taken: Taken, stems: &mut Vec<Vec<u16>>) {
        // An affix is never all of a word, unless the dictionary says so.
        let most = word.len() - usize::from(!self.affixes.directives.full_strip);
        if prefixes {
            let found = self.affixes.prefixes.at_start_of(word.iter().copied());
            for (length, rules) in found.take_while(|(length, _)| *length <= most) {
                self.take(Kind::Prefix, &word[length..], rules, taken, stems);
            }
        }
        let found = self
            .affixes
            .suffixes
            .at_start_of(word.iter().rev().copied());
        for (length, rules) in found.take_while(|(length, _)| *length <= most) {
            let rest = &word[..word.len() - length];
            self.take(Kind::Suffix, rest, rules, taken, stems);
        }
    }

    /// Applies those of `rules` that fit, whose affix leaves `rest` of a word.
    fn take(
        &self,
        kind: Kind,
        rest: &[u16],
        rules: &[RuleId],
        taken: Taken,
        stems: &mut Vec<Vec<u16>>,
    ) {
        for id in rules {
            let rule = &self.affixes.rules[*id];
            let same = match kind {
                Kind::Prefix => taken.outer_prefix,
                Kind::Suffix => taken.suffix,
            };
            let is_empty = rule.strip.is_empty() && rest.is_empty();
            if same == Some(*id)
                || is_empty
                || !self.affixes.can_follow(rule, taken)
                || !rule.condition.accepts(kind, rest)
            {
                continue;
            }
            let before = match kind {
                Kind::Prefix => [&rule.strip, rest].concat(),
                Kind::Suffix => [rest, &rule.strip].concat(),
            };
            self.without_affix(kind, &before, *id, taken, stems);
        }
    }

    /// Looks for the stems of `word`, which was one with the affix of the rule `id`.
    fn without_affix(
        &self,
        kind: Kind,
        word: &[u16],
        id: RuleId,
        before: Taken,
        stems: &mut Vec<Vec<u16>>,
    ) {
        let affixes = &self.affixes;
        let mut taken = before;
        // No prefix comes after a suffix.
        let is_second_suffix = before.suffix.is_some();
        match kind {
            Kind::Prefix => {
                taken.prefixes += 1;
                let place = match before.outer_prefix {
                    None => &mut taken.outer_prefix,
                    Some(_) => &mut taken.inner_prefix,
                };
                *place = Some(id);
            }
            Kind::Suffix => taken.suffix = Some(id),
        }
        if !affixes.needs_another(kind, id, before) {
            for form in self.words.forms(word) {
                if self.takes(*form, id, taken) {
                    stems.push(self.stem(word, *form));
                }
            }
        }
        if is_second_suffix {
            return;
        }
        if let Some(prefixes) = affixes.goes_on(kind, &affixes.rules[id], taken) {
            self.take_affixes(word, prefixes, taken, stems);
        }
    }

    /// Whether the word of `form` can have the affix of the rule `last`, and the prefix that was taken off before it.
    fn takes(&self, form: Form, last: RuleId, taken: Taken) -> bool {
        let affixes = &self.affixes;
        let flag = affixes.rules[last].flag;
        if !self.has(form, flag) && !affixes.adds(taken.prefix(), flag) {
            return false;
        }
        if let (Some(prefix), None) = (taken.outer_prefix, taken.inner_prefix) {
            let flag = affixes.rules[prefix].flag;
            if !self.has(form, flag) && !affixes.adds(Some(last), flag) {
                return false;
            }
        }
        !self.has(form, affixes.directives.only_in_compound)
    }
}

impl Affixes {
    /// Whether a word can have the affix of `rule` inside those of `taken`.
    fn can_follow(&self, rule: &Rule, taken: Taken) -> bool {
        if self.sets.has(rule.adds, self.directives.only_in_compound) {
            return false;
        }
        match (taken.outer_prefix, taken.suffix) {
            (None, None) => true,
            (Some(_), None) => rule.crosses,
            (_, Some(suffix)) => rule.crosses && self.sets.has(rule.adds, self.rules[suffix].flag),
        }
    }

    /// Whether a word with the affix of the rule `id` is only one with another affix, which is not among those of
    /// `before`.
    fn needs_another(&self, kind: Kind, id: RuleId, before: Taken) -> bool {
        let circumfix = |rule| self.adds(rule, self.directives.circumfix);
        if kind == Kind::Suffix && circumfix(before.prefix()) != circumfix(Some(id)) {
            return true;
        }
        let needs = |rule| self.adds(rule, self.directives.needs_affix);
        let previous = before.suffix.or(before.prefix());
        needs(Some(id)) && (kind == Kind::Prefix || previous.is_none() || needs(previous))
    }

    /// Whether to look for more affixes after that of `rule`, the last of `taken`, and if so, whether for prefixes too.
    fn goes_on(&self, kind: Kind, rule: &Rule, taken: Taken) -> Option<bool> {
        let two_prefixes = self.directives.two_prefixes;
        let has_second = |table: &Table| table.is_second(rule.flag);
        let count = taken.prefixes.min(2) + usize::from(taken.suffix.is_some());
        match (kind, count) {
            _ if !rule.crosses || taken.prefixes == MOST_PREFIXES => None,
            (Kind::Prefix, 1) => Some(two_prefixes && has_second(&self.prefixes)),
            (Kind::Prefix, _) => Some(true),
            (Kind::Suffix, 1 | 2) if !two_prefixes && has_second(&self.suffixes) => Some(false),
            _ => None,
        }
    }
}

/// `word` with a capital after its first apostrophe that has a small letter behind it: `Sant'Elia` for `SANT'ELIA`.
fn after_apostrophe(word: &[u16]) -> Option<Vec<u16>> {
    let next = (2..word.len())
        .filter(|at| word[at - 1] == APOSTROPHE)
        .find(|at| case::upper(word[*at]) != word[*at])?;
    let mut word = word.to_vec();
    word[next] = case::upper(word[next]);
    Some(word)
}

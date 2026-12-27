//! What a hit shows of a field: its fragments with the marked words in tags, and where those stand.

use std::borrow::Cow;

use serde_json::{Value, json};

use super::{
    breaks::Breaks,
    options::{FieldOptions, Scanner},
    passages::{self, Cut, Passage, Word},
};

/// The values of a field in UTF-16 units, in which Java counts.
pub(super) struct Texts {
    pub units: Vec<Vec<u16>>,
    /// The unit at each byte of the values that are not all ASCII.
    places: Vec<Option<Vec<usize>>>,
}

impl Texts {
    pub fn of(values: &[Cow<'_, str>]) -> Self {
        let places = values
            .iter()
            .map(|value| (!value.is_ascii()).then(|| places(value)));
        Self {
            units: values
                .iter()
                .map(|value| value.encode_utf16().collect())
                .collect(),
            places: places.collect(),
        }
    }

    /// The unit at the byte `at` of a value.
    pub fn unit(&self, value: usize, at: usize) -> usize {
        self.places[value].as_ref().map_or(at, |places| places[at])
    }
}

/// The number of units before each byte of `text`, and before its end.
fn places(text: &str) -> Vec<usize> {
    let mut places = Vec::with_capacity(text.len() + 1);
    let mut units = 0;
    for c in text.chars() {
        places.extend(std::iter::repeat_n(units, c.len_utf8()));
        units += c.len_utf16();
    }
    places.push(units);
    places
}

/// The fragments of `texts` with `words` in them, or the start of one when there are none and `options` ask for it.
/// The values of a `keyword` field are not cut.
pub(super) fn fragments(
    texts: &Texts,
    words: &[Word],
    options: &FieldOptions,
    (is_whole, html): (bool, bool),
) -> Vec<Value> {
    let most = usize::try_from(options.number_of_fragments).unwrap_or(0);
    let size = usize::try_from(options.fragment_size).unwrap_or(0);
    let cut = match options.scanner {
        _ if is_whole || most == 0 => Cut::Value,
        Scanner::Word => Cut::At(Breaks::Word),
        _ if size == 0 => Cut::At(Breaks::Sentence),
        _ => Cut::Sentences(size),
    };
    let most = if most == 0 { usize::MAX } else { most };
    let mut found = passages::of(&texts.units, words, cut, most);
    if options.by_score {
        found.sort_by(|a, b| b.score.total_cmp(&a.score));
    }
    if found.is_empty()
        && let Ok(size @ 1..) = usize::try_from(options.no_match_size)
    {
        found.extend(passages::beginning(&texts.units, size));
    }
    let shown = found.iter().map(|passage| {
        let text = &texts.units[passage.value];
        shown(text, passage, options, html)
    });
    let is_shown = |text: &String| !text.trim().is_empty();
    shown.filter(is_shown).map(Value::String).collect()
}

/// `passage` of `text` with its words in tags. Words that overlap, such as the pairs of `cjk`, are in one.
fn shown(text: &[u16], passage: &Passage, options: &FieldOptions, html: bool) -> String {
    let mut out = String::new();
    let add = |out: &mut String, start: usize, end: usize| {
        let piece = String::from_utf16_lossy(&text[start..end]);
        if html {
            out.push_str(&escaped(&piece));
        } else {
            out.push_str(&piece);
        }
    };
    let mut at = passage.start;
    let mut words = passage.words.iter().peekable();
    while let Some(word) = words.next() {
        let mut end = word.end;
        // As in Lucene, a mark ends with the last of them, also when that one is in another.
        while let Some(next) = words.next_if(|next| next.start < end) {
            end = next.end;
        }
        let end = end.min(passage.end);
        add(&mut out, at, word.start);
        out.push_str(&options.pre_tag);
        add(&mut out, word.start, end);
        out.push_str(&options.post_tag);
        at = end;
    }
    add(&mut out, at, passage.end.max(at));
    if out.ends_with(['\u{2029}', '\0']) {
        out.pop();
    }
    // Java's `trim`.
    out.trim_matches(|c| c <= ' ').to_owned()
}

/// Where the marks of the values, whose numbers among the field's are `places`, stand.
pub(super) fn offsets(words: &[Word], places: &[usize]) -> Value {
    let mut marks: Vec<(usize, usize, usize)> = Vec::new();
    for word in words {
        match marks.last_mut() {
            Some((value, _, end)) if *value == word.value && word.start < *end => *end = word.end,
            _ => marks.push((word.value, word.start, word.end)),
        }
    }
    let marks = marks.into_iter().map(|(value, start, end)| {
        json!({"value": places[value], "start_offset": start, "end_offset": end})
    });
    marks.collect()
}

pub(super) fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
        .replace('/', "&#x2F;")
}

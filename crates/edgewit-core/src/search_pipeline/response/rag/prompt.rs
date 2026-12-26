//! What a model is asked: what it is told to do, the hits, what was said before, and the question.

use serde_json::{Value, json};

use crate::search::generative::{Block, Picture};

/// What a model is told when nobody says it, in OpenSearch's words.
const INSTRUCTIONS: &str = "Generate a concise and informative answer in less than 100 words for the given question, \
                            taking into context: - An enumerated list of search results- A rephrase of the question \
                            that was used to generate the search results- The conversation historyCite search results \
                            using [${number}] notation.Do not repeat yourself, and NEVER repeat anything in the chat \
                            history.If there are any necessary steps or procedures in your answer, enumerate them.";

/// A question from before and its answer. A message that somebody else kept can lack one of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Exchange {
    question: Option<String>,
    answer: Option<String>,
}

impl Exchange {
    /// Those in `messages`, a list as a conversation has them.
    pub(super) fn all(messages: &Value) -> Vec<Self> {
        let messages = messages.as_array().into_iter().flatten();
        let text = |message: &Value, name| message.get(name)?.as_str().map(str::to_owned);
        messages
            .map(|message| Self {
                question: text(message, "input"),
                answer: text(message, "response"),
            })
            .collect()
    }

    /// What it says, and who.
    fn said(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let question = self.question.as_deref().map(|text| ("user", text));
        let answer = self.answer.as_deref().map(|text| ("assistant", text));
        question.into_iter().chain(answer)
    }
}

/// All that a model is asked.
#[derive(Debug)]
pub(super) struct Prompt<'a> {
    pub system: Option<String>,
    pub instructions: Option<String>,
    pub contexts: &'a [String],
    /// The oldest first.
    pub history: &'a [Exchange],
    pub question: Option<&'a str>,
    /// What the user says instead of a question.
    pub blocks: &'a [Block],
}

/// How a server wants the parts of a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    OpenAi,
    Converse,
}

impl Form {
    fn text(self, text: &str) -> Value {
        match self {
            Self::OpenAi => json!({"type": "text", "text": text}),
            Self::Converse => json!({"text": text}),
        }
    }

    /// `block`, or `None` when the server takes nothing of its kind.
    fn block(self, block: &Block) -> Option<Value> {
        Some(match (self, block) {
            (_, Block::Text(text)) => self.text(text),
            (Self::OpenAi, Block::Image { format, source }) => {
                let url = match source {
                    Picture::Data(data) => format!("data:image/{format};base64,{data}"),
                    Picture::Url(url) => url.clone(),
                };
                json!({"type": "image_url", "image_url": {"url": url}})
            }
            (Self::Converse, Block::Image { format, source }) => {
                let Picture::Data(data) = source else {
                    return None;
                };
                json!({"image": {"format": format, "source": {"bytes": data}}})
            }
            (Self::Converse, Block::Document(file)) => json!({"document": {
                "format": file.format, "name": file.name, "source": {"bytes": file.data},
            }}),
            (Self::OpenAi, Block::Document(_)) => return None,
        })
    }
}

impl Prompt<'_> {
    /// Tells the model something when nobody else does.
    fn told(&mut self) {
        if self.system.is_none() && self.instructions.is_none() {
            self.instructions = Some(INSTRUCTIONS.to_owned());
        }
    }

    fn results(&self) -> impl Iterator<Item = String> {
        let contexts = self.contexts.iter().zip(1..);
        contexts.map(|(context, at)| format!("SEARCH RESULT {at}: {context}"))
    }

    /// The messages of a chat, as a JSON text.
    pub(super) fn messages(mut self, form: Form) -> String {
        self.told();
        let mut messages = Vec::new();
        if let Some(system) = &self.system {
            messages.push(("system", vec![form.text(system)]));
        }
        let mut asked: Vec<Value> = self
            .instructions
            .iter()
            .map(|text| form.text(text))
            .collect();
        asked.extend(self.results().map(|text| form.text(&text)));
        messages.push(("user", asked));
        for (at, (role, text)) in self.history.iter().flat_map(Exchange::said).enumerate() {
            let text = form.text(text);
            match messages.last_mut() {
                Some((_, parts)) if at == 0 && role == "user" => parts.push(text),
                _ => messages.push((role, vec![text])),
            }
        }
        let asked: Vec<Value> = if self.blocks.is_empty() {
            let question = format!("QUESTION: {}\n", self.question.unwrap_or_default());
            vec![form.text(&question), form.text("ANSWER:")]
        } else {
            let blocks = self.blocks.iter();
            blocks.filter_map(|block| form.block(block)).collect()
        };
        match messages.last_mut() {
            Some(("user", parts)) => parts.extend(asked),
            _ => messages.push(("user", asked)),
        }
        let messages = messages.into_iter();
        let messages = messages.map(|(role, parts)| json!({"role": role, "content": parts}));
        messages.collect::<Value>().to_string()
    }

    /// All in one text, for a model that takes nothing else.
    pub(super) fn text(mut self) -> String {
        self.told();
        let told = [&self.system, &self.instructions].into_iter().flatten();
        let mut lines: Vec<String> = told.cloned().collect();
        lines.extend(self.results());
        let history = self.history.iter().flat_map(Exchange::said);
        lines.extend(history.map(|(role, text)| format!("{role}: {text}")));
        if self.blocks.is_empty() {
            let question = self.question.unwrap_or_default();
            lines.push(format!("QUESTION: {question}"));
        }
        lines.extend(self.blocks.iter().filter_map(|block| match block {
            Block::Text(text) => Some(text.clone()),
            _ => None,
        }));
        lines.push(String::new());
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests;

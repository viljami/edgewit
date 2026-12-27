//! The answer of a model that comes bit by bit (ADR 0375): what its server is asked for that, and what each part of the
//! answer means. In the end it is the answer that the model would have given at once.

mod frames;
mod sse;

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{
    Refusal,
    fields::Fields,
    predict::{Plan, Request},
};

/// How a server streams, by what `_llm_interface` calls it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    OpenAi,
    Gemini,
    Bedrock,
}

const OPENAI: &str = "openai/v1/chat/completions";

/// The path of Bedrock that answers at once, and the one that does not.
const AT_ONCE: &str = "/converse";
const STREAMED: &str = "/converse-stream";

impl Kind {
    fn named(name: &str) -> Result<Self, Refusal> {
        match name.trim().to_lowercase().as_str() {
            OPENAI => Ok(Self::OpenAi),
            "gemini/v1beta/generatecontent" => Ok(Self::Gemini),
            "bedrock/converse" | "bedrock/converse/claude" => Ok(Self::Bedrock),
            _ => Err(Refusal::bad(format!("Unsupported llm interface: {name}"))),
        }
    }

    /// `request`, so that its answer is streamed.
    fn ask(self, request: &mut Request) {
        let accepted = match self {
            Self::Bedrock => {
                let (path, query) = match request.url.split_once('?') {
                    Some((path, query)) => (path, Some(query)),
                    None => (request.url.as_str(), None),
                };
                if let Some(start) = path.strip_suffix(AT_ONCE) {
                    let query = query.map(|query| format!("?{query}")).unwrap_or_default();
                    request.url = format!("{start}{STREAMED}{query}");
                }
                "application/vnd.amazon.eventstream"
            }
            Self::OpenAi | Self::Gemini => "text/event-stream",
        };
        if self == Self::OpenAi
            && let Ok(Value::Object(mut body)) = serde_json::from_str(&request.body)
        {
            body.insert("stream".to_owned(), true.into());
            request.body = Value::Object(body).to_string();
        }
        request
            .headers
            .push(("Accept".to_owned(), accepted.to_owned()));
    }
}

impl Plan {
    /// The request of the call, for an answer that is streamed, and what reads that.
    ///
    /// # Errors
    ///
    /// The model does not say with `_llm_interface` how it streams, or does so in a way that Edgewit does not know.
    pub fn streamed(&self) -> Result<(Request, Reader), Refusal> {
        let name = self.interface.as_deref().unwrap_or_default();
        let kind = Kind::named(name)?;
        let request = self.requests.first().cloned();
        let mut request = request.ok_or_else(|| Refusal::bad("there is nothing to ask"))?;
        kind.ask(&mut request);
        Ok((request, Reader::new(kind)))
    }
}

/// A tool that the model wants to run, as far as it has said so.
#[derive(Debug, Default)]
struct Call {
    id: String,
    name: String,
    input: String,
}

/// Reads an answer as it comes.
#[derive(Debug)]
pub struct Reader {
    kind: Kind,
    lines: sse::Lines,
    frames: frames::Frames,
    text: String,
    calls: BTreeMap<u64, Call>,
    usage: Option<Value>,
}

fn text<'a>(value: &'a Value, path: &str) -> Option<&'a str> {
    let text = value.pointer(path)?.as_str()?;
    Some(text).filter(|text| !text.is_empty())
}

fn failed(status: u16, what: &str) -> Refusal {
    Refusal::status(status, format!("Error from remote service: {what}"))
}

impl Reader {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            lines: sse::Lines::default(),
            frames: frames::Frames::default(),
            text: String::new(),
            calls: BTreeMap::new(),
            usage: None,
        }
    }

    /// What the next `bytes` of the answer add to it, in the order in which it comes.
    ///
    /// # Errors
    ///
    /// The server says that it failed, or the bytes are nothing that it may answer.
    pub fn read(&mut self, bytes: &[u8]) -> Result<Vec<String>, Refusal> {
        let mut said = Vec::new();
        if self.kind == Kind::Bedrock {
            for frame in self.frames.read(bytes)? {
                said.extend(self.bedrock(&frame)?);
            }
            return Ok(said);
        }
        for data in self.lines.read(bytes) {
            // OpenSearch passes over what is no JSON too, and `[DONE]` is none.
            let Ok(part) = serde_json::from_str::<Value>(&data) else {
                continue;
            };
            if part.get("error").is_some_and(|error| !error.is_null()) {
                return Err(failed(500, &data));
            }
            match self.kind {
                Kind::Gemini => said.extend(self.gemini(&part)),
                _ => said.extend(self.openai(&part)),
            }
        }
        Ok(said)
    }

    fn openai(&mut self, part: &Value) -> Vec<String> {
        let mut said = Vec::new();
        if let Some(usage) = part.get("usage").filter(|usage| usage.is_object()) {
            self.usage = Some(usage.clone());
        }
        if let Some(more) = text(part, "/choices/0/delta/content") {
            self.text += more;
            said.push(more.to_owned());
        }
        let calls = part.pointer("/choices/0/delta/tool_calls");
        let Some(Value::Array(calls)) = calls else {
            return said;
        };
        for call in calls {
            let known = self.calls.entry(call["index"].as_u64().unwrap_or_default());
            let known = known.or_default();
            known.id += text(call, "/id").unwrap_or_default();
            known.name += text(call, "/function/name").unwrap_or_default();
            known.input += text(call, "/function/arguments").unwrap_or_default();
        }
        said.push(json!(calls).to_string());
        said
    }

    fn gemini(&mut self, part: &Value) -> Vec<String> {
        let mut said = Vec::new();
        if let Some(usage) = part.get("usageMetadata") {
            self.usage = Some(usage.clone());
        }
        let parts = part.pointer("/candidates/0/content/parts");
        for part in parts.and_then(Value::as_array).into_iter().flatten() {
            if let Some(more) = text(part, "/text") {
                self.text += more;
                said.push(more.to_owned());
            }
            if let Some(name) = text(part, "/functionCall/name") {
                let call = Call {
                    id: name.to_owned(),
                    name: name.to_owned(),
                    input: part["functionCall"]["args"].to_string(),
                };
                self.calls.insert(self.calls.len() as u64, call);
                said.push(part["functionCall"].to_string());
            }
        }
        said
    }

    fn bedrock(&mut self, frame: &frames::Frame) -> Result<Option<String>, Refusal> {
        let part: Value = serde_json::from_slice(&frame.payload).unwrap_or(Value::Null);
        if let Some(kind) = &frame.exception {
            let status = if kind.starts_with("throttling") {
                429
            } else if kind.starts_with("validation") {
                400
            } else {
                500
            };
            return Err(failed(status, part["message"].as_str().unwrap_or(kind)));
        }
        let index = part["contentBlockIndex"].as_u64().unwrap_or_default();
        Ok(match frame.event.as_str() {
            "contentBlockStart" => {
                if let Some(name) = text(&part, "/start/toolUse/name") {
                    let call = self.calls.entry(index).or_default();
                    name.clone_into(&mut call.name);
                    call.id += text(&part, "/start/toolUse/toolUseId").unwrap_or_default();
                }
                None
            }
            "contentBlockDelta" => {
                if let Some(more) = text(&part, "/delta/toolUse/input") {
                    self.calls.entry(index).or_default().input += more;
                    return Ok(Some(more.to_owned()));
                }
                let more = text(&part, "/delta/text");
                self.text += more.unwrap_or_default();
                more.map(str::to_owned)
            }
            "metadata" => {
                self.usage = part.get("usage").cloned();
                None
            }
            _ => None,
        })
    }

    /// The answer that the model would have given at once, and whether it wants a tool to run.
    #[must_use]
    pub fn finish(self) -> (Fields, bool) {
        let is_call = !self.calls.is_empty();
        let calls = self.calls.into_values();
        let (text, usage) = (self.text, self.usage);
        let input = |call: &Call| {
            let read = serde_json::from_str(&call.input).ok();
            let read = read.filter(|input: &Value| !input.is_null());
            read.unwrap_or_else(|| json!({}))
        };
        let mut answer = Map::new();
        let named = match self.kind {
            Kind::OpenAi => {
                let mut message = json!({"role": "assistant"});
                if !is_call || !text.is_empty() {
                    message["content"] = text.into();
                }
                if is_call {
                    let calls = calls.map(|call| {
                        let input = if call.input.is_empty() {
                            "{}"
                        } else {
                            &call.input
                        };
                        json!({"id": call.id, "type": "function",
                            "function": {"name": call.name, "arguments": input}})
                    });
                    message["tool_calls"] = calls.collect();
                }
                let end = if is_call { "tool_calls" } else { "stop" };
                let choice = json!({"message": message, "finish_reason": end});
                answer.insert("choices".to_owned(), json!([choice]));
                "usage"
            }
            Kind::Gemini => {
                let calls = calls
                    .map(|call| json!({"functionCall": {"name": call.name, "args": input(&call)}}));
                let parts = said(&text).into_iter().chain(calls);
                let content = json!({"role": "model", "parts": parts.collect::<Value>()});
                let candidate = json!({"content": content, "finishReason": "STOP"});
                answer.insert("candidates".to_owned(), json!([candidate]));
                "usageMetadata"
            }
            Kind::Bedrock => {
                let calls = calls.map(|call| {
                    json!({"toolUse": {
                        "toolUseId": call.id, "name": call.name, "input": input(&call),
                    }})
                });
                let parts = said(&text).into_iter().chain(calls);
                let message = json!({"role": "assistant", "content": parts.collect::<Value>()});
                answer.insert("output".to_owned(), json!({"message": message}));
                let end = if is_call { "tool_use" } else { "end_turn" };
                answer.insert("stopReason".to_owned(), end.into());
                "usage"
            }
        };
        answer.extend(usage.map(|usage| (named.to_owned(), usage)));
        (answer, is_call)
    }
}

/// The part of an answer with `text`, if there is any.
fn said(text: &str) -> Option<Value> {
    (!text.is_empty()).then(|| json!({"text": text}))
}

#[cfg(test)]
mod tests;

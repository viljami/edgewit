//! `retrieval_augmented_generation` (ADR 0350): a model answers a question out of the hits, and out of what was said before
//! when the search names a conversation.
//! <https://docs.opensearch.org/3.10/vector-search/ai-search/conversational-search/>

mod prompt;
mod provider;

use serde_json::{Map, Value, json};

use self::{
    prompt::{Exchange, Prompt},
    provider::Provider,
};
use super::{Context, Step, hits};
use crate::{
    error::IndexError,
    ingest::{config::Config, java, models::Wish},
    search::generative::Parameters,
};

pub(super) const NAME: &str = "retrieval_augmented_generation";

/// How many earlier messages the model gets when the search does not say it.
const MESSAGES: i32 = 10;

const NOT_ASKED: &str = "generative_qa_parameters not found. Please provide ext.generative_qa_parameters to proceed. For \
                         more info, refer: https://opensearch.org/docs/latest/search-plugins/conversational-search/\
                         #step-6-use-the-pipeline-for-rag";

#[derive(Debug)]
pub struct Rag {
    model: String,
    /// The fields of the hits that the model reads.
    fields: Vec<String>,
    llm_model: Option<String>,
    system_prompt: Option<String>,
    user_instructions: Option<String>,
}

/// Reads the options of the processor.
pub(super) fn parse(config: &mut Config) -> Result<Rag, IndexError> {
    let model = config.string("model_id")?;
    let fields = config.list("context_field_list")?;
    if fields.is_empty() {
        return Err(config.error(
            Some("context_field_list"),
            "[context_field_list] required property can't be empty.",
        ));
    }
    Ok(Rag {
        model,
        fields,
        llm_model: config.opt_string("llm_model")?,
        system_prompt: config.opt_string("system_prompt")?,
        user_instructions: config.opt_string("user_instructions")?,
    })
}

impl Step for Rag {
    fn run(&self, answer: &mut Value, context: &mut Context<'_>) -> Result<(), IndexError> {
        let asked = Parameters::of(context.search)?;
        let asked = asked.ok_or_else(|| IndexError::illegal_argument(NOT_ASKED))?;
        let name = asked.llm_model.as_deref().or(self.llm_model.as_deref());
        let name = name.ok_or_else(|| IndexError::illegal_argument("llm_model cannot be null."))?;
        let memory = asked.memory_id.as_deref();
        if memory.is_some_and(|memory| memory.trim().is_empty()) {
            return Err(IndexError::illegal_argument(
                "Empty conversation_id is not allowed.",
            ));
        }
        let contexts = self.contexts(hits(answer), asked.context_size)?;
        let history = match memory {
            None => Vec::new(),
            Some(memory) => {
                let count = u32::try_from(asked.message_size.unwrap_or(MESSAGES)).unwrap_or(0);
                if count == 0 {
                    return Err(IndexError::validation(
                        "The number of interactions to retrieve must be positive",
                    ));
                }
                let wish = Wish::History(count);
                let Some(said) = context.models.answers(memory, wish, &[""], 1)? else {
                    return Ok(());
                };
                said.iter().flat_map(Exchange::all).collect()
            }
        };
        let or = |given: &Option<String>, own: &Option<String>| {
            let text = given.as_ref().or(own.as_ref());
            text.filter(|text| !text.is_empty()).cloned()
        };
        let prompt = Prompt {
            system: or(&asked.system_prompt, &self.system_prompt),
            instructions: or(&asked.user_instructions, &self.user_instructions),
            contexts: &contexts,
            history: &history,
            question: asked.llm_question.as_deref(),
            blocks: &asked.blocks,
        };
        let provider = Provider::of(name, asked.llm_response_field.as_deref());
        let parameters = json!({"parameters": provider.parameters(prompt)}).to_string();
        let models = &mut *context.models;
        let Some(said) = models.answers(&self.model, Wish::Generated, &[&parameters], 1)? else {
            return Ok(());
        };
        let mut generated = Map::new();
        match provider.read(said.first().unwrap_or(&Value::Null))? {
            Err(why) => {
                generated.insert("error".to_owned(), why.into());
            }
            Ok(text) => {
                if let Some(memory) = memory {
                    let message = json!({
                        "input": asked.llm_question,
                        "prompt_template": self.template(),
                        "response": text,
                        "origin": NAME,
                        "additional_info": {"metadata": json!(contexts).to_string()},
                    });
                    let message = message.to_string();
                    let kept = models.answers(memory, Wish::Remembered, &[&message], 1)?;
                    let Some(kept) = kept else {
                        return Ok(());
                    };
                    generated.extend(kept.into_iter().map(|id| ("message_id".to_owned(), id)));
                }
                generated.insert("answer".to_owned(), text.into());
            }
        }
        answer["ext"][NAME] = generated.into();
        Ok(())
    }
}

impl Rag {
    /// What the first `most` of `hits` have in the fields, one field after the other.
    fn contexts(&self, hits: &[Value], most: Option<i32>) -> Result<Vec<String>, IndexError> {
        let most = most.map_or(usize::MAX, |most| usize::try_from(most).unwrap_or_default());
        let mut contexts = Vec::new();
        for hit in hits.iter().take(most) {
            for field in &self.fields {
                let value = hit["_source"].get(field).filter(|value| !value.is_null());
                let value = value.ok_or_else(|| {
                    IndexError::illegal_argument(format!(
                        "Context {field} not found in search hit {hit}"
                    ))
                })?;
                contexts.push(java::to_string(value));
            }
        }
        Ok(contexts)
    }

    /// The prompts of the pipeline, as a conversation keeps them.
    fn template(&self) -> String {
        let prompts = [
            ("system", &self.system_prompt),
            ("user", &self.user_instructions),
        ];
        let prompts = prompts.iter().filter_map(|(role, prompt)| {
            let prompt = prompt.as_ref().filter(|prompt| !prompt.is_empty())?;
            Some(json!({"role": role, "content": prompt}))
        });
        prompts.collect::<Value>().to_string()
    }
}

#[cfg(test)]
mod tests;

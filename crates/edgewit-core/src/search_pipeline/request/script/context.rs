//! `ctx.request_context`: what the processors of a search keep for those after them.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use edgewit_painless::{
    classes::Done,
    fault::Fault,
    value::{Lookup, Value, class_of, wrong_class},
};

#[derive(Debug)]
pub(super) struct Context(pub(super) Rc<RefCell<BTreeMap<String, Value>>>);

impl Lookup for Context {
    fn class(&self) -> &'static str {
        "org.opensearch.search.pipeline.common.ScriptRequestProcessor.RequestContextMap"
    }

    fn get(&self, key: &str) -> Done {
        Ok(self.0.borrow().get(key).cloned().unwrap_or(Value::Null))
    }

    fn has(&self, key: &str) -> bool {
        self.0.borrow().get(key).is_some_and(|kept| !kept.is_null())
    }

    fn find(&self, key: &Value) -> Done {
        match key {
            Value::Text(key) => self.get(key),
            _ => Ok(Value::Null),
        }
    }

    fn holds(&self, key: &Value) -> Result<bool, Fault> {
        Ok(matches!(key, Value::Text(key) if self.has(key)))
    }

    fn put(&self, key: &Value, value: &Value) -> Option<Done> {
        let name = match key {
            Value::Text(name) => name.to_string(),
            // Nothing finds it again.
            Value::Null => return Some(Ok(Value::Null)),
            key => return Some(Err(wrong_class(&class_of(key), "java.lang.String"))),
        };
        let before = self.0.borrow_mut().insert(name, value.clone());
        Some(Ok(before.unwrap_or(Value::Null)))
    }

    fn own(&self, method: &str) -> Option<Done> {
        super::refused(method)
    }
}

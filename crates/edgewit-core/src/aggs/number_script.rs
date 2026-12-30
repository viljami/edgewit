//! Scripts that see numbers alone (ADR 0489): those of `bucket_script`, `bucket_selector`, `moving_fn` and
//! `script_heuristic`. They run on what the aggregations around them found.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/index/>

use std::cmp::Ordering;

use edgewit_expression::Expression;
use edgewit_painless::{
    map::{Entry, Kept, Map},
    types::{Num, Type},
    value::{MapKind, Object, Value, compare, show},
};

use crate::{
    error::IndexError,
    painless::{self, Definition, For, Made, run},
    scripts::Shelf,
    search::scripted::found,
};

/// A name that a script reads in its `params`, and the number there; `None` where a bucket has none.
pub type Var = (String, Option<f64>);

/// A script that is ready to run. Its params are one map for all its runs, which it can change.
#[derive(Debug)]
pub struct NumberScript {
    ready: Made,
    /// What its errors call it.
    name: String,
    params: Value,
}

impl NumberScript {
    /// The script of `definition` for `context`, looked up among `scripts` if it is a stored one.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` for a stored script that is not there, and those of [`Definition::ready`].
    pub fn on(definition: &Definition, context: For, scripts: &Shelf) -> Result<Self, IndexError> {
        let definition = found(definition, scripts)?;
        Ok(Self {
            ready: definition.made(context)?,
            name: definition.named().to_owned(),
            params: painless::params_of(definition.params())?,
        })
    }

    /// What a `bucket_script` makes of `vars`.
    ///
    /// # Errors
    ///
    /// 400 `script_exception` for what the script throws.
    pub fn value(&self, vars: &[Var]) -> Result<Option<f64>, IndexError> {
        match &self.ready {
            Made::Painless(script) => {
                let value = run(script, &self.name, vec![self.beside(vars)])?;
                Ok(value.as_double())
            }
            Made::Expression(script) => self.reckoned(script, vars).map(Some),
        }
    }

    /// Whether a `bucket_selector` keeps the bucket of `vars`; an `expression` does with 1.
    ///
    /// # Errors
    ///
    /// 400 `script_exception` for what the script throws.
    pub fn keeps(&self, vars: &[Var]) -> Result<bool, IndexError> {
        match &self.ready {
            Made::Painless(script) => {
                let value = run(script, &self.name, vec![self.beside(vars)])?;
                Ok(matches!(value, Value::Bool(true)))
            }
            Made::Expression(script) => {
                let value = self.reckoned(script, vars)?;
                Ok(value.partial_cmp(&1.0).is_some_and(Ordering::is_eq))
            }
        }
    }

    /// What `script` gives. It has to read every param and all of `vars`, and what nobody gives it is 0.
    fn reckoned(&self, script: &Expression, vars: &[Var]) -> Result<f64, IndexError> {
        let refused = |why: &str| {
            let class = "org.apache.lucene.expressions.js.JavascriptCompiler$CompiledExpression";
            Err(IndexError::illegal_argument(format!(
                "Error using {class}. {why}"
            )))
        };
        let names = script.variables();
        let mut numbers = vec![0.0; names.len()];
        let own = self.own();
        let is_covered = |name: &str| vars.iter().any(|(var, _)| var == name);
        let own = own.iter().filter(|(name, _)| !is_covered(name));
        for (name, value) in own.chain(vars) {
            let Some(at) = names.iter().position(|known| known == name) else {
                return refused(&format!(
                    "The variable [{name}] does not exist in the executable expressions script."
                ));
            };
            let Some(value) = value else {
                return refused(&format!(
                    "Executable expressions scripts can only process numbers.  The variable [{name}] is not a number."
                ));
            };
            numbers[at] = *value;
        }
        script.run(&|at| Ok(numbers[at]))
    }

    /// The params, with the numbers of those that are one.
    fn own(&self) -> Vec<Var> {
        let Value::Object(params) = &self.params else {
            return Vec::new();
        };
        let Object::Map(_, params) = &**params else {
            return Vec::new();
        };
        let params = params.borrow();
        let is_number = |value: &Value| !matches!(value, Value::Char(_));
        let own = params.entries().map(|Entry { key, value, .. }| {
            let number = Some(value).filter(|value| is_number(value));
            (show(key), number.and_then(Value::as_double))
        });
        own.collect()
    }

    /// What a `moving_fn` makes of a window of `values`.
    ///
    /// # Errors
    ///
    /// 400 `script_exception` for what the script throws.
    pub fn moving(&self, values: &[f64]) -> Result<f64, IndexError> {
        let values = values.iter().copied().map(Value::Double).collect();
        self.double(vec![Value::array(Type::Num(Num::Double), values)])
    }

    /// The score that a `script_heuristic` gives for `counts`.
    ///
    /// # Errors
    ///
    /// 400 `script_exception` for what the script throws.
    pub fn score(&self, counts: [(&str, u64); 4]) -> Result<f64, IndexError> {
        for (name, count) in counts {
            let count = i64::try_from(count).unwrap_or(i64::MAX);
            put(&self.params, name, Value::object(Object::Count(count)));
        }
        self.double(Vec::new())
    }

    fn double(&self, more: Vec<Value>) -> Result<f64, IndexError> {
        let Made::Painless(script) = &self.ready else {
            return Ok(f64::NAN);
        };
        let given = std::iter::once(self.params.clone()).chain(more);
        let value = run(script, &self.name, given.collect())?;
        Ok(value.as_double().unwrap_or(f64::NAN))
    }

    /// The params with `vars` over them, in a map of their own.
    fn beside(&self, vars: &[Var]) -> Value {
        let mut map = Map::new(Kept::Hashed);
        if let Value::Object(params) = &self.params
            && let Object::Map(_, params) = &**params
        {
            map = params.borrow().clone();
        }
        let map = Value::map(MapKind::Hash, map);
        for (name, value) in vars {
            put(&map, name, value.map_or(Value::Null, Value::Double));
        }
        map
    }
}

fn put(map: &Value, name: &str, value: Value) {
    if let Value::Object(map) = map
        && let Object::Map(_, map) = &**map
    {
        // Texts can always be compared.
        let _ = map.borrow_mut().put(Value::text(name), value, &mut compare);
    }
}

#[cfg(test)]
mod tests;

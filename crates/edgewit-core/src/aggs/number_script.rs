//! Scripts that see numbers alone (ADR 0489): those of `bucket_script`, `bucket_selector`, `moving_fn` and
//! `script_heuristic`. They run on what the aggregations around them found.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/index/>

use std::sync::Arc;

use edgewit_painless::{
    Script as Painless,
    map::{Kept, Map},
    types::{Num, Type},
    value::{MapKind, Object, Value, compare},
};

use super::{
    render::number,
    script::{Failure, Script, Val},
};
use crate::{
    error::IndexError,
    painless::{self, Definition, For, run},
    scripts::Shelf,
    search::scripted::found,
};

/// A name that a script reads in its `params`, and the number there; `None` where a bucket has none.
pub type Var = (String, Option<f64>);

/// A script that is ready to run. Its params are one map for all its runs, which it can change.
#[derive(Debug)]
pub struct NumberScript {
    ready: Ready,
    /// What its errors call it.
    name: String,
    params: Value,
}

#[derive(Debug)]
enum Ready {
    Painless(Arc<Painless>),
    Expression(Script),
}

impl NumberScript {
    /// The script of `definition` for `context`, looked up among `scripts` if it is a stored one.
    ///
    /// # Errors
    ///
    /// 404 `resource_not_found_exception` for a stored script that is not there, and those of [`Definition::ready`].
    pub fn on(definition: &Definition, context: For, scripts: &Shelf) -> Result<Self, IndexError> {
        let definition = found(definition, scripts)?;
        let takes_expressions = matches!(context, For::BucketScript | For::BucketSelector);
        let ready = if takes_expressions && definition.lang == "expression" {
            Ready::Expression(Script::expression(&definition)?)
        } else {
            Ready::Painless(definition.ready(context)?)
        };
        Ok(Self {
            ready,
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
            Ready::Painless(script) => {
                let value = run(script, &self.name, vec![self.beside(vars)])?;
                Ok(value.as_double())
            }
            Ready::Expression(script) => match script.run(vals(vars)) {
                Ok(Val::Null) => Ok(None),
                result => result.and_then(Val::number).map(Some),
            }
            .map_err(|failure| IndexError::script(script, failure.cause())),
        }
    }

    /// Whether a `bucket_selector` keeps the bucket of `vars`; an `expression` does with 1.
    ///
    /// # Errors
    ///
    /// 400 `script_exception` for what the script throws.
    pub fn keeps(&self, vars: &[Var]) -> Result<bool, IndexError> {
        match &self.ready {
            Ready::Painless(script) => {
                let value = run(script, &self.name, vec![self.beside(vars)])?;
                Ok(matches!(value, Value::Bool(true)))
            }
            Ready::Expression(script) => match script.run(vals(vars)) {
                Ok(Val::Num(value)) => Ok(number(value) == number(1.0)),
                Ok(_) => Err(Failure::Type),
                Err(failure) => Err(failure),
            }
            .map_err(|failure| IndexError::script(script, failure.cause())),
        }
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
        let Ready::Painless(script) = &self.ready else {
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

fn vals(vars: &[Var]) -> Vec<(String, Val)> {
    let of = |(name, value): &Var| (name.clone(), value.map_or(Val::Null, Val::Num));
    vars.iter().map(of).collect()
}

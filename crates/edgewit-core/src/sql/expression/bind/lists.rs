//! The functions of lists whose types follow from those of the values (ADR 0415): `array`, `mvappend`, and those given an
//! expression for each value.

use super::{Binder, Bound, Node, choice::common};
use crate::{
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{
            Dialect, Expr,
            lambda::{Each, How, Reduce},
            value::Val,
        },
        kind::Kind,
    },
};

impl Binder<'_> {
    /// Whether `name` is one of the functions here.
    pub(super) fn is_of_lists(&self, name: &str) -> bool {
        let names = [
            "array",
            "mvappend",
            "transform",
            "filter",
            "exists",
            "forall",
            "reduce",
            "mvmap",
        ];
        self.dialect == Dialect::Ppl && names.contains(&name)
    }

    pub(super) fn list_call(&self, name: &str, args: &[Expr]) -> Result<Bound, SqlError> {
        match (name, args) {
            ("array", args) => self.array(self.all(args)?),
            ("mvappend", args) => {
                let args = args.iter().map(|arg| self.with_every_value(arg));
                let args = args.collect::<Result<Vec<_>, _>>()?;
                let kinds: Vec<Kind> = args.iter().map(|arg| values_kind(&arg.kind)).collect();
                let kind = common(kinds.iter()).unwrap_or(Kind::Undefined);
                Ok(Bound::new(Kind::list(kind), Node::Appended(args)))
            }
            ("reduce", [list, base, Expr::Lambda(names, merge), end @ ..])
                if names.len() == 2 && end.len() < 2 =>
            {
                self.reduce(list, base, names, merge, end.first())
            }
            (_, [list, Expr::Lambda(names, body)])
                if names.len() == 1 || (name == "transform" && names.len() == 2) =>
            {
                self.each(name, list, names, body)
            }
            (_, args) => Err(self.unresolved(
                name,
                &self.all(args)?,
                "an expression for its values is missing",
            )),
        }
    }

    /// The arguments, an expression for values as the integer that the errors name it.
    fn all(&self, args: &[Expr]) -> Result<Vec<Bound>, SqlError> {
        let bound = args.iter().map(|arg| match arg {
            Expr::Lambda(..) => Ok(Bound::new(FieldType::Integer, Node::Constant(Val::Null))),
            arg => self.bind(arg),
        });
        bound.collect()
    }

    /// `arg`, a field with all its values where an expression elsewhere computes with the first.
    fn with_every_value(&self, arg: &Expr) -> Result<Bound, SqlError> {
        let bound = self.bind(arg)?;
        Ok(match &bound.node {
            Node::Field(name) => Bound::new(bound.kind.clone(), Node::Values(name.clone())),
            _ => bound,
        })
    }

    fn array(&self, args: Vec<Bound>) -> Result<Bound, SqlError> {
        if args.iter().any(|arg| arg.kind.core() == "ARRAY") {
            let why = "unsupported object class org.apache.calcite.avatica.util.ArrayImpl";
            return Err(self.wrong(why.to_owned()));
        }
        let has_text = args.iter().any(|arg| arg.kind.is_string());
        let is_shown = |arg: &Bound| arg.kind != FieldType::Boolean;
        let kind = if args.is_empty() || (has_text && args.iter().all(is_shown)) {
            Some(FieldType::Keyword.into())
        } else {
            common(args.iter().map(|arg| &arg.kind))
        };
        let Some(kind) = kind else {
            let types: Vec<String> = args.iter().map(sql_type).collect();
            let why = format!(
                "fail to create array with fixed type: At line 0, column 0: Cannot infer return type for array; operand \
                 types: [{}]",
                types.join(", ")
            );
            return Err(self.unresolved("array", &args, &why));
        };
        Ok(Bound::new(Kind::list(kind), Node::List(args)))
    }

    /// The error of a call whose types fit no way to compute it.
    fn unresolved(&self, name: &str, args: &[Bound], why: &str) -> SqlError {
        let types: Vec<&str> = args.iter().map(|arg| arg.kind.core()).collect();
        self.wrong(format!(
            "Cannot resolve function: {}, arguments: [{}], caused by: {why}",
            name.to_ascii_uppercase(),
            types.join(",")
        ))
    }

    /// `list` where it is one.
    fn list(&self, name: &str, list: &Expr) -> Result<Bound, SqlError> {
        let list = self.bind(list)?;
        match list.kind.core() {
            "ARRAY" | "UNDEFINED" => Ok(list),
            _ => Err(self.unresolved(name, &[list], "the first argument is no list")),
        }
    }

    /// `body` where each of `names` stands for a value of the type beside it.
    fn within(&self, names: &[(&String, &Kind)], body: &Expr) -> Result<Bound, SqlError> {
        let field = |name: &str| {
            let own = names.iter().find(|(own, _)| *own == name);
            own.map_or_else(|| (self.field)(name), |(_, kind)| Ok((*kind).clone()))
        };
        let binder = Binder {
            dialect: self.dialect,
            field: &field,
            in_lambda: true,
        };
        binder.bind(body)
    }

    fn each(
        &self,
        name: &str,
        list: &Expr,
        names: &[String],
        body: &Expr,
    ) -> Result<Bound, SqlError> {
        let list = self.list(name, list)?;
        let (value, place) = (list.kind.element(), FieldType::Integer.into());
        let typed: Vec<(&String, &Kind)> = names.iter().zip([&value, &place]).collect();
        let mut read = Vec::new();
        body.fields(&mut read);
        read.retain(|field| !names.contains(field));
        let body = self.within(&typed, body)?;
        let how = match name {
            "filter" => How::Filter,
            "exists" => How::Exists,
            "forall" => How::Forall,
            _ => How::Transform,
        };
        let kind = match how {
            How::Transform => Kind::list(body.kind.clone()),
            How::Filter => list.kind.clone(),
            How::Exists | How::Forall => FieldType::Boolean.into(),
        };
        if how != How::Transform && !matches!(body.kind.core(), "BOOLEAN" | "UNDEFINED") {
            return Err(self.unresolved(name, &[list, body], "the expression is no condition"));
        }
        let names = names.to_vec();
        let each = Each {
            how,
            list,
            names,
            body,
            read,
        };
        Ok(Bound::new(kind, Node::Each(Box::new(each))))
    }

    fn reduce(
        &self,
        list: &Expr,
        base: &Expr,
        names: &[String],
        merge: &Expr,
        end: Option<&Expr>,
    ) -> Result<Bound, SqlError> {
        let list = self.list("reduce", list)?;
        let base = self.bind(base)?;
        let value = list.kind.element();
        let merged =
            |so_far: &Kind| self.within(&[(&names[0], so_far), (&names[1], &value)], merge);
        // The type of what comes out may be wider than that of the base: then it is what goes in again.
        let first = merged(&base.kind)?;
        let merge = merged(&first.kind)?;
        let finish = match end {
            None => None,
            Some(Expr::Lambda(own, body)) if own.len() == 1 => {
                let body = self.within(&[(&own[0], &merge.kind)], body)?;
                Some((own[0].clone(), body))
            }
            Some(_) => {
                return Err(self.unresolved(
                    "reduce",
                    &[list, base, merge],
                    "the last argument is no expression of one value",
                ));
            }
        };
        let kind = finish
            .as_ref()
            .map_or(&merge.kind, |(_, body)| &body.kind)
            .clone();
        let names = [names[0].clone(), names[1].clone()];
        let reduce = Reduce {
            list,
            base,
            names,
            merge,
            last: finish,
        };
        Ok(Bound::new(kind, Node::Reduce(Box::new(reduce))))
    }
}

/// The type of the values that an argument of `mvappend` adds.
fn values_kind(kind: &Kind) -> Kind {
    if kind.core() == "ARRAY" {
        kind.element()
    } else {
        kind.clone()
    }
}

/// The type of an argument as Calcite names it: a text of one letter is a `CHAR`.
fn sql_type(arg: &Bound) -> String {
    let name = match (&arg.node, arg.kind.core()) {
        (Node::Constant(Val::Text(text)), _) if text.chars().count() == 1 => "CHAR(1)",
        (Node::Constant(Val::Real(real)), _) => {
            let shown = real.abs().to_string();
            let (whole, fraction) = shown.split_once('.').unwrap_or((&shown, "0"));
            let places = fraction.len();
            return format!("DECIMAL({}, {places})", whole.len() + places);
        }
        (_, "STRING") => "VARCHAR",
        (_, "LONG") => "BIGINT",
        (_, name) => name,
    };
    name.to_owned()
}

#[cfg(test)]
mod tests;

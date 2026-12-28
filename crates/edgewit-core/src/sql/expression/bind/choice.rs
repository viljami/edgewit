//! What picks one of several values: `CASE`, `IF`, `IFNULL`, `NULLIF` and `COALESCE`; and the functions of any value:
//! `ISNULL`, `ISNOTNULL`, `TYPEOF`, and `LIKE` written as a call.

use super::{Binder, Bound, Node, not, truth};
use crate::{
    ppl,
    sql::{
        SqlError,
        expression::{Dialect, signature::COMPARED, value::Val},
        kind::Kind,
        parser::Op,
    },
};

const IF: &str = "{[BOOLEAN,BYTE,BYTE],[BOOLEAN,SHORT,SHORT],[BOOLEAN,INTEGER,INTEGER],[BOOLEAN,LONG,LONG],\
                  [BOOLEAN,FLOAT,FLOAT],[BOOLEAN,DOUBLE,DOUBLE],[BOOLEAN,STRING,STRING],[BOOLEAN,BOOLEAN,BOOLEAN],\
                  [BOOLEAN,DATE,DATE],[BOOLEAN,TIME,TIME],[BOOLEAN,TIMESTAMP,TIMESTAMP],[BOOLEAN,INTERVAL,INTERVAL],\
                  [BOOLEAN,IP,IP],[BOOLEAN,GEO_POINT,GEO_POINT],[BOOLEAN,BINARY,BINARY],[BOOLEAN,STRUCT,STRUCT],\
                  [BOOLEAN,ARRAY,ARRAY]}";

impl Binder<'_> {
    /// The call of `name`, which is none of the functions of a signature table.
    pub(super) fn choose(&self, name: &str, mut args: Vec<Bound>) -> Result<Bound, SqlError> {
        match (name, args.len()) {
            ("if", _) => {
                let mut args = self.takes(name, IF, args)?.into_iter();
                let (when, then, otherwise) = (args.next(), args.next(), args.next());
                let part = |part: Option<Bound>| part.unwrap_or_else(Bound::null);
                Self::cases(vec![(part(when), part(then))], part(otherwise))
            }
            ("ifnull", _) => {
                let args = self.takes(name, COMPARED, args)?;
                let kind = args[0].kind.clone();
                Ok(Bound::new(kind, Node::First(args)))
            }
            ("nullif", _) => {
                let args = self.takes(name, COMPARED, args)?;
                let equal = self.compare(Op::Eq, args[0].clone(), args[1].clone())?;
                Self::cases(vec![(equal, Bound::null())], args[0].clone())
            }
            ("coalesce", 1..) => match common(args.iter().map(|arg| &arg.kind)) {
                Some(kind) => Ok(Bound::new(kind, Node::First(args))),
                None => Err(self.mismatch(name, "{[COMPARABLE_TYPE...]}", &args)),
            },
            ("isnull" | "isnotnull" | "typeof", 1) => {
                let value = args.remove(0);
                Ok(match name {
                    "isnull" => truth(Node::IsNull(Box::new(value))),
                    "isnotnull" => not(vec![truth(Node::IsNull(Box::new(value)))]),
                    _ => Bound::new(
                        crate::mapping::FieldType::Keyword,
                        Node::Constant(Val::Text(self.type_name(&value.kind))),
                    ),
                })
            }
            ("isnull" | "isnotnull" | "typeof", _) => Err(self.mismatch(name, "{[ANY]}", &args)),
            ("ilike", _) => Err(self.mismatch(name, "{[STRING,STRING]}", &args)),
            ("coalesce", _) => Err(self.mismatch(name, "{[COMPARABLE_TYPE...]}", &args)),
            _ => Err(SqlError {
                status: 400,
                kind: "UnsupportedOperationException".to_owned(),
                reason: "Invalid SQL query".to_owned(),
                details: format!("The following method is not supported in Schema: {name}"),
            }),
        }
    }

    /// `CASE` with `whens`, all of whose values have one type; in PPL numbers of several are the widest.
    pub(super) fn cases(whens: Vec<(Bound, Bound)>, otherwise: Bound) -> Result<Bound, SqlError> {
        let results = || {
            let thens = whens.iter().map(|(_, then)| then);
            thens.chain([&otherwise]).map(|result| &result.kind)
        };
        let Some(kind) = common(results()) else {
            let found: Vec<&str> = results().map(Kind::core).collect();
            return Err(SqlError::semantic(format!(
                "All result types of CASE clause must be the same, but found [{}]",
                found.join(", ")
            )));
        };
        Ok(Bound::new(kind, Node::Case(whens, Box::new(otherwise))))
    }

    /// The type's name as `TYPEOF` gives it.
    fn type_name(&self, kind: &Kind) -> String {
        let name = match self.dialect {
            Dialect::Sql if kind.is_string() => kind.name(),
            Dialect::Sql => kind.core(),
            Dialect::Ppl => ppl::type_name(kind),
        };
        name.to_ascii_uppercase()
    }
}

/// The one type of values of the types `kinds`, of several number types the widest; `NULL` has any.
pub(super) fn common<'a>(kinds: impl Iterator<Item = &'a Kind>) -> Option<Kind> {
    let mut found = Kind::Undefined;
    for kind in kinds {
        if found == Kind::Undefined || (found.rank().is_some() && kind.rank() > found.rank()) {
            found = kind.clone();
        } else if *kind != Kind::Undefined
            && kind.core() != found.core()
            && (kind.rank().is_none() || found.rank().is_none())
        {
            return None;
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests;

//! The classes that a script may use, as `GET /_scripts/painless/_context` lists them.

use std::collections::BTreeMap;

use super::{CLASSES, Class, Method};
use crate::types::{Num, Type};

/// A class with everything that a script can call on it.
#[derive(Debug)]
pub struct Shown {
    pub name: String,
    pub makes: Vec<Member>,
    pub statics: Vec<Member>,
    pub members: Vec<Member>,
    pub constants: Vec<Member>,
}

/// A constructor, a method or a constant of a class.
#[derive(Debug)]
pub struct Member {
    /// The class that has it.
    pub of: String,
    pub name: &'static str,
    pub gives: String,
    pub takes: Vec<String>,
}

/// Every class, by its name, the types without one first.
#[must_use]
pub fn shown() -> Vec<Shown> {
    let nums = [
        Num::Byte,
        Num::Short,
        Num::Char,
        Num::Int,
        Num::Long,
        Num::Float,
        Num::Double,
    ];
    let plain = nums.map(|num| num.names().0);
    let plain = plain.into_iter().chain(["boolean", "void"]);
    let plain = plain.map(|name| Shown {
        name: name.to_owned(),
        makes: Vec::new(),
        statics: Vec::new(),
        members: Vec::new(),
        constants: Vec::new(),
    });
    let mut classes: Vec<Shown> = plain.chain(CLASSES.iter().map(class)).collect();
    classes.sort_by(|one, other| one.name.cmp(&other.name));
    classes
}

fn class(class: &'static Class) -> Shown {
    let own = |method| member(class, method);
    let mut statics: Vec<Member> = class.statics.values().flatten().map(own).collect();
    sort(&mut statics);
    let mut makes: Vec<Member> = class.makes.iter().map(own).collect();
    sort(&mut makes);
    // The nearest class counts for a method that several have.
    let mut members = BTreeMap::new();
    for of in class.is.iter().map(|class| class.get()) {
        for method in of.members.values().flatten() {
            let key = (method.name, method.takes.len());
            members.entry(key).or_insert_with(|| member(of, method));
        }
    }
    let mut constants: Vec<Member> = class
        .constants
        .iter()
        .map(|(name, (gives, _))| Member {
            of: java(class.name),
            name,
            gives: type_name(gives),
            takes: Vec::new(),
        })
        .collect();
    sort(&mut constants);
    Shown {
        name: java(class.name),
        makes,
        statics,
        members: members.into_values().collect(),
        constants,
    }
}

fn sort(members: &mut [Member]) {
    members.sort_by_key(|member| (member.name, member.takes.len()));
}

fn member(of: &Class, method: &Method) -> Member {
    Member {
        of: java(of.name),
        name: method.name,
        gives: type_name(&method.gives),
        takes: method.takes.iter().map(type_name).collect(),
    }
}

/// Java's name of a class: `java.util.Map$Entry` for `java.util.Map.Entry`.
fn java(name: &str) -> String {
    let mut shown = String::with_capacity(name.len());
    let mut is_inner = false;
    for (at, part) in name.split('.').enumerate() {
        if at > 0 {
            shown.push(if is_inner { '$' } else { '.' });
        }
        shown.push_str(part);
        is_inner = part.starts_with(|first: char| first.is_uppercase());
    }
    shown
}

fn type_name(of: &Type) -> String {
    match of {
        Type::Void => "void".to_owned(),
        Type::Def => "org.opensearch.painless.lookup.def".to_owned(),
        Type::Bool => "boolean".to_owned(),
        Type::Num(num) => num.names().0.to_owned(),
        Type::Class(class) => java(class.get().name),
        Type::Array(inner) => match &**inner {
            Type::Array(_) => format!("[{}", type_name(inner)),
            Type::Bool => "[Z".to_owned(),
            Type::Num(Num::Long) => "[J".to_owned(),
            Type::Num(num) => format!("[{}", num.names().0[..1].to_uppercase()),
            inner => format!("[L{};", type_name(inner)),
        },
    }
}

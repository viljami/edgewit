//! The classes that a script may use, as `GET /_scripts/painless/_context` lists them.

use std::collections::BTreeMap;

use super::{CLASSES, Class, FUNCTIONS, Library, Method, is_in, without_a_class};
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

/// A function that is called without a class.
#[derive(Debug)]
pub struct Function {
    pub member: Member,
    /// How many of its arguments do not change, if OpenSearch keeps something between its calls.
    pub kept: Option<usize>,
}

/// Every class that scripts with `library` have, by its name, the types without one first.
#[must_use]
pub fn shown(library: Library) -> Vec<Shown> {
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
    let own = CLASSES
        .iter()
        .filter(|class| is_in(class.within, library) && !FUNCTIONS.contains(&class.name));
    let own = own.map(|of| class(of, library));
    let mut classes: Vec<Shown> = plain.chain(own).collect();
    classes.sort_by(|one, other| one.name.cmp(&other.name));
    classes
}

/// The functions that scripts with `library` call without the name of a class.
#[must_use]
pub fn functions(library: Library) -> Vec<Function> {
    let Some(class) = without_a_class(library).map(super::ClassId::get) else {
        return Vec::new();
    };
    let shown = class.statics.values().flatten().map(|method| {
        let mut member = member(class, method);
        let kept = kept(method);
        if let Some((name, _)) = &kept {
            member.of = format!("{}${name}", member.of);
        }
        if [
            "randomScore",
            "termFreq",
            "totalTermFreq",
            "sumTotalTermFreq",
        ]
        .contains(&method.name)
        {
            let script = "org.opensearch.script.ScoreScript";
            member.takes.insert(0, script.to_owned());
        } else if method.name == "emit" {
            let script = "org.opensearch.script.DerivedFieldScript";
            member.takes.insert(0, script.to_owned());
        }
        Function {
            member,
            kept: kept.map(|(_, count)| count),
        }
    });
    let mut shown: Vec<Function> = shown.collect();
    let key = |of: &Function| (of.member.of.clone(), of.member.name);
    shown.sort_by_key(key);
    shown
}

/// The class that OpenSearch keeps between the calls of `method`, and how many of its arguments it is made with.
fn kept(method: &Method) -> Option<(String, usize)> {
    let name = method.name;
    let upper = name[..1].to_uppercase() + &name[1..];
    Some(match name {
        "saturation" | "sigmoid" => return None,
        "emit" if method.takes.len() == 1 => ("EmitSingle".to_owned(), 1),
        "emit" => ("GeoPoint".to_owned(), 1),
        "randomScore" if method.takes.len() == 1 => (upper + "Doc", 2),
        "randomScore" => (upper + "Field", 3),
        _ if name.starts_with("decay") => (upper, 4),
        _ => (upper, 1),
    })
}

fn class(class: &'static Class, library: Library) -> Shown {
    let own = |method| member(class, method);
    let mut statics: Vec<Member> = class.statics.values().flatten().map(own).collect();
    sort(&mut statics);
    let mut makes: Vec<Member> = class.makes.iter().map(own).collect();
    sort(&mut makes);
    // The nearest class counts for a method that several have.
    let mut members = BTreeMap::new();
    for of in class.is.iter().map(|class| class.get()) {
        let all = of.members.values().flatten();
        for method in all.filter(|method| is_in(method.within, library)) {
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

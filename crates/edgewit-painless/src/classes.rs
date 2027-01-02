//! The classes that a script may use, with what Edgewit does for each of their methods.
//!
//! Each file below lists classes in the words of OpenSearch's own allowlists: `int indexOf(String,int)`.

use std::{collections::HashMap, sync::LazyLock};

use crate::{fault::Fault, run::Run, types::Type, value::Value};

/// What a native method gives.
pub type Done = Result<Value, Fault>;
/// A method: its arguments start with the object that it is called on, unless it is static.
pub type Native = fn(&mut Run<'_>, &[Value]) -> Done;

/// The scripts that a class or a method is for, by the name of their context; `None` is for all.
pub type Library = Option<&'static str>;

/// A constant of a class.
pub type Fixed = fn() -> Value;

/// Methods by their names, of which some take another count of arguments.
type Named = HashMap<&'static str, Vec<Method>>;

/// A class as its file lists it.
pub struct Listed {
    /// Java's name, with a `.` before the name of an inner class.
    pub name: &'static str,
    /// What it extends, by short names.
    pub is: &'static [&'static str],
    pub within: Library,
    /// The method that a lambda stands for, if this is a functional interface.
    pub lambda: Option<&'static str>,
    /// `(int)`: how it is made.
    pub makes: &'static [(&'static str, Native)],
    /// `int length()`, `static int max(int,int)`, and `ingest: String sha1()` for scripts of one context.
    pub has: &'static [(&'static str, Native)],
    /// What it has in common with other classes, in which `this` stands for each of them.
    pub shares: &'static [&'static [(&'static str, Native)]],
    /// `int MAX_VALUE`.
    pub constants: &'static [(&'static str, Fixed)],
}

impl Listed {
    /// A class with no members of its own.
    pub const PLAIN: Self = Self {
        name: "",
        is: &["Object"],
        within: None,
        lambda: None,
        makes: &[],
        has: &[],
        shares: &[],
        constants: &[],
    };
}

mod averages;
pub mod base64;
mod big;
mod boxed;
mod characters;
mod collectors;
mod decimals;
mod documents;
mod emits;
mod entries;
mod exceptions;
pub mod facts;
mod format;
mod functions;
mod given;
mod integers;
mod iterables;
mod lists;
mod maps;
mod math;
mod objects;
mod optionals;
mod patterns;
mod processors;
pub mod scores;
mod sets;
mod shown;
mod sorted;
mod streams;
mod strings;
mod text;
mod times;
mod tools;
mod vectors;
pub mod watched;

pub use shown::{Function, Member, Shown, functions, shown};

/// Every file's classes.
static FILES: [&[Listed]; 37] = [
    objects::CLASSES,
    strings::CLASSES,
    characters::CLASSES,
    boxed::CLASSES,
    math::CLASSES,
    iterables::CLASSES,
    lists::CLASSES,
    vectors::CLASSES,
    maps::CLASSES,
    entries::CLASSES,
    sets::CLASSES,
    sorted::CLASSES,
    functions::CLASSES,
    streams::CLASSES,
    collectors::CLASSES,
    optionals::CLASSES,
    exceptions::CLASSES,
    patterns::CLASSES,
    processors::CLASSES,
    base64::CLASSES,
    averages::CLASSES,
    tools::CLASSES,
    big::CLASSES,
    documents::CLASSES,
    scores::CLASSES,
    emits::CLASSES,
    facts::CLASSES,
    watched::CLASSES,
    times::FILES[0],
    times::FILES[1],
    times::FILES[2],
    times::FILES[3],
    times::FILES[4],
    times::FILES[5],
    times::FILES[6],
    times::FILES[7],
    times::FILES[8],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClassId(usize);

#[derive(Debug)]
pub struct Method {
    pub name: &'static str,
    /// The types of its arguments, without the object that it is called on.
    pub takes: Vec<Type>,
    pub gives: Type,
    pub does: Native,
    within: Library,
}

#[derive(Debug)]
pub struct Class {
    pub name: &'static str,
    /// Itself and everything that it extends, nearest first.
    is: Vec<ClassId>,
    pub within: Library,
    lambda: Option<&'static str>,
    makes: Vec<Method>,
    members: Named,
    statics: Named,
    constants: HashMap<&'static str, (Type, Fixed)>,
}

static NAMES: LazyLock<HashMap<&'static str, ClassId>> = LazyLock::new(|| {
    let mut names = HashMap::new();
    for (at, listed) in FILES.iter().copied().flatten().enumerate() {
        names.insert(listed.name, ClassId(at));
        names.insert(short(listed.name), ClassId(at));
    }
    names
});

static CLASSES: LazyLock<Vec<Class>> =
    LazyLock::new(|| FILES.iter().copied().flatten().map(class).collect());

/// `Map.Entry` of `java.util.Map.Entry`: what stands after the packages, whose names are small.
fn short(name: &'static str) -> &'static str {
    let is_class = |at: &usize| {
        let first = name[*at..].chars().next();
        first.is_some_and(char::is_uppercase)
    };
    let starts = std::iter::once(0).chain(name.match_indices('.').map(|(at, _)| at + 1));
    { starts }.find(is_class).map_or(name, |at| &name[at..])
}

/// The class that a script calls `name`.
#[must_use]
pub fn named(name: &str) -> Option<ClassId> {
    NAMES.get(name).copied()
}

/// The function `name` with `count` arguments that scripts with `library` call without the name of a class.
#[must_use]
pub fn imported(name: &str, count: usize, library: Library) -> Option<&'static Method> {
    without_a_class(library)?.of_class(name, count)
}

/// The class of the functions that scripts with `library` call without its name.
fn without_a_class(library: Library) -> Option<ClassId> {
    let mut all = FUNCTIONS.into_iter().filter_map(named);
    all.find(|class| is_in(class.get().within, library))
}

/// The classes of such functions.
const FUNCTIONS: [&str; 2] = [scores::FUNCTIONS, emits::FUNCTIONS];

/// Java's full name of `class`, which may be given by its short one.
#[must_use]
pub fn full_name(class: &'static str) -> &'static str {
    named(class).map_or(class, |class| class.get().name)
}

fn class(listed: &'static Listed) -> Class {
    let mut is = Vec::new();
    ancestors(listed.name, &mut is);
    let mut class = Class {
        name: listed.name,
        is,
        within: listed.within,
        lambda: listed.lambda,
        makes: Vec::new(),
        members: HashMap::new(),
        statics: HashMap::new(),
        constants: HashMap::new(),
    };
    for (signature, does) in listed.makes {
        class.makes.push(method(signature, *does));
    }
    let own = std::iter::once(&listed.has).chain(listed.shares);
    for (signature, does) in own.copied().flatten() {
        let is_static = signature.starts_with("static ");
        let mut method = method(signature.trim_start_matches("static "), *does);
        if signature.starts_with("this ") {
            method.gives = type_named(listed.name);
        }
        let kept = if is_static {
            &mut class.statics
        } else {
            &mut class.members
        };
        kept.entry(method.name).or_default().push(method);
    }
    for (constant, value) in listed.constants {
        if let Some((of, name)) = constant.split_once(' ') {
            class.constants.insert(name, (type_named(of), *value));
        }
    }
    class
}

fn listed(name: &str) -> Option<(ClassId, &'static Listed)> {
    let id = named(name)?;
    let mut classes = FILES.iter().copied().flatten();
    classes.nth(id.0).map(|listed| (id, listed))
}

/// Puts `name` and everything that it extends into `found`, the nearest first.
fn ancestors(name: &str, found: &mut Vec<ClassId>) {
    let Some((id, class)) = listed(name) else {
        return;
    };
    if found.contains(&id) {
        return;
    }
    found.push(id);
    for parent in class.is {
        ancestors(parent, found);
    }
}

fn type_named(name: &str) -> Type {
    Type::named(name).unwrap_or(Type::Def)
}

/// `int indexOf(String,int)`, or `(int)` for a constructor.
fn method(signature: &'static str, does: Native) -> Method {
    let own = signature.split_once(": ");
    let (within, signature) = own.map_or((None, signature), |(name, rest)| (Some(name), rest));
    let (head, takes) = signature.split_once('(').unwrap_or((signature, ")"));
    let (gives, name) = head.split_once(' ').unwrap_or(("void", head));
    let takes = takes.trim_end_matches(')').split(',');
    Method {
        name,
        takes: takes
            .filter(|class| !class.is_empty())
            .map(|class| type_named(class.trim()))
            .collect(),
        gives: type_named(gives),
        does,
        within,
    }
}

/// Whether scripts with `library` have what is `within` one.
#[must_use]
pub fn is_in(within: Library, library: Library) -> bool {
    within.is_none() || within == library
}

/// The method `name` with `count` arguments.
fn with(methods: &'static Named, name: &str, count: usize) -> Option<&'static Method> {
    let mut methods = methods.get(name)?.iter();
    methods.find(|method| method.takes.len() == count)
}

impl ClassId {
    #[must_use]
    pub fn get(self) -> &'static Class {
        &CLASSES[self.0]
    }

    /// Whether a value of this class is one of `other`.
    #[must_use]
    pub fn is(self, other: Self) -> bool {
        self.get().is.contains(&other)
    }

    /// The method `name` with `count` arguments of a value of this class, for scripts with `library`.
    #[must_use]
    pub fn member(self, name: &str, count: usize, library: Library) -> Option<&'static Method> {
        let of = |class: &ClassId| with(&class.get().members, name, count);
        let found = self.get().is.iter().find_map(of)?;
        is_in(found.within, library).then_some(found)
    }

    #[must_use]
    pub fn of_class(self, name: &str, count: usize) -> Option<&'static Method> {
        with(&self.get().statics, name, count)
    }

    /// The constructor with `count` arguments.
    #[must_use]
    pub fn maker(self, count: usize) -> Option<&'static Method> {
        let makes = &self.get().makes;
        makes.iter().find(|maker| maker.takes.len() == count)
    }

    #[must_use]
    pub fn constant(self, name: &str) -> Option<(&'static Type, Value)> {
        let (of, value) = self.get().constants.get(name)?;
        Some((of, value()))
    }

    /// What a lambda for this class has to be, if it is a functional interface.
    #[must_use]
    pub fn lambda(self) -> Option<&'static Method> {
        let name = self.get().lambda?;
        self.get().members.get(name)?.first()
    }
}

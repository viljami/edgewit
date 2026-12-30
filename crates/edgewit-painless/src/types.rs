//! The types of values, and what operators make of them, as OpenSearch 3.10.1's `AnalyzerCaster` decides it.

use crate::classes::{self, ClassId, Library};

/// The primitive types that hold a number, from narrow to wide. A `char` is a number too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Num {
    Byte,
    Short,
    Char,
    Int,
    Long,
    Float,
    Double,
}

/// The type of an expression, as far as it is known before the script runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Type {
    Void,
    /// Anything: looked at when the script runs.
    Def,
    Bool,
    Num(Num),
    Class(ClassId),
    Array(Box<Self>),
}

impl Num {
    /// The primitive type, and the class of its boxed values.
    #[must_use]
    pub fn names(self) -> (&'static str, &'static str) {
        match self {
            Self::Byte => ("byte", "java.lang.Byte"),
            Self::Short => ("short", "java.lang.Short"),
            Self::Char => ("char", "java.lang.Character"),
            Self::Int => ("int", "java.lang.Integer"),
            Self::Long => ("long", "java.lang.Long"),
            Self::Float => ("float", "java.lang.Float"),
            Self::Double => ("double", "java.lang.Double"),
        }
    }

    pub const ALL: [Self; 7] = [
        Self::Byte,
        Self::Short,
        Self::Char,
        Self::Int,
        Self::Long,
        Self::Float,
        Self::Double,
    ];

    /// Whether every value of this type is one of `wide` without a cast.
    #[must_use]
    pub fn widens_to(self, wide: Self) -> bool {
        self == wide || (self < wide && wide != Self::Char && wide > Self::Byte)
    }
}

impl Type {
    /// Whether scripts with `library` have this type.
    #[must_use]
    pub fn is_in(&self, library: Library) -> bool {
        match self {
            Self::Class(class) => classes::is_in(class.get().within, library),
            Self::Array(item) => item.is_in(library),
            _ => true,
        }
    }

    pub const INT: Self = Self::Num(Num::Int);

    /// The type that a script calls `name`, such as `int`, `String` or `java.util.List[]`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        if let Some(of) = name.strip_suffix("[]") {
            let of = Self::named(of).filter(|of| *of != Self::Void)?;
            return Some(Self::Array(Box::new(of)));
        }
        Some(match name {
            "void" => Self::Void,
            "def" => Self::Def,
            "boolean" => Self::Bool,
            _ => match Num::ALL.iter().find(|num| num.names().0 == name) {
                Some(num) => Self::Num(*num),
                None => Self::Class(classes::named(name)?),
            },
        })
    }

    /// The class `name`, which must be one of [`classes`].
    #[must_use]
    pub fn class(name: &str) -> Self {
        classes::named(name).map_or(Self::Def, Self::Class)
    }

    /// The name of the type in messages.
    #[must_use]
    pub fn name(&self) -> String {
        match self {
            Self::Void => "void".to_owned(),
            Self::Def => "def".to_owned(),
            Self::Bool => "boolean".to_owned(),
            Self::Num(num) => num.names().0.to_owned(),
            Self::Class(class) => class.get().name.to_owned(),
            Self::Array(of) => format!("{}[]", of.name()),
        }
    }

    #[must_use]
    pub fn is_primitive(&self) -> bool {
        matches!(self, Self::Void | Self::Bool | Self::Num(_))
    }

    #[must_use]
    pub fn is_class(&self, name: &str) -> bool {
        matches!(self, Self::Class(class) if class.get().name == name)
    }

    /// The number in a boxed class: `long` for `Long`.
    #[must_use]
    pub fn boxed(&self) -> Option<Num> {
        let Self::Class(class) = self else {
            return None;
        };
        let name = class.get().name;
        Num::ALL.into_iter().find(|num| num.names().1 == name)
    }

    /// Whether a value of type `other` is one of this type, as Java's `isAssignableFrom` says it.
    #[must_use]
    pub fn takes(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Class(wide), Self::Class(narrow)) => narrow.is(*wide),
            (Self::Class(wide), Self::Array(_)) => wide.get().name == "java.lang.Object",
            (Self::Array(wide), Self::Array(narrow)) => {
                wide == narrow
                    || match (&**wide, &**narrow) {
                        (Self::Def, _) => false,
                        (Self::Class(wide), Self::Def) => wide.get().name == "java.lang.Object",
                        _ => !narrow.is_primitive() && wide.takes(narrow),
                    }
            }
            (Self::Def, _) => !other.is_primitive(),
            _ => self == other,
        }
    }
}

/// What a calculation with one value of `from` is done in.
#[must_use]
pub fn promoted(from: &Type, has_fractions: bool) -> Option<Type> {
    match from {
        Type::Def => Some(Type::Def),
        Type::Num(Num::Float | Num::Double) if !has_fractions => None,
        Type::Num(num) => Some(Type::Num((*num).max(Num::Int))),
        _ => None,
    }
}

/// What a calculation with values of `left` and `right` is done in.
#[must_use]
pub fn promoted_both(left: &Type, right: &Type, has_fractions: bool) -> Option<Type> {
    if *left == Type::Def || *right == Type::Def {
        return Some(Type::Def);
    }
    let is_fraction = |of: &Type| matches!(of, Type::Num(Num::Float | Num::Double));
    let widest = [left, right]
        .into_iter()
        .filter(|of| has_fractions || !is_fraction(of))
        .filter_map(|of| match of {
            Type::Num(num) => Some(*num),
            _ => None,
        })
        .max()?;
    Some(Type::Num(widest.max(Num::Int)))
}

/// What `+` makes of two values.
#[must_use]
pub fn added(left: &Type, right: &Type) -> Option<Type> {
    let text = Type::class("String");
    if *left == text || *right == text {
        return Some(text);
    }
    promoted_both(left, right, true)
}

/// What `^` makes of two values.
#[must_use]
pub fn xored(left: &Type, right: &Type) -> Option<Type> {
    let is_def = *left == Type::Def || *right == Type::Def;
    if !is_def && (*left == Type::Bool || *right == Type::Bool) {
        return Some(Type::Bool);
    }
    promoted_both(left, right, false)
}

/// What `==` compares two values as.
#[must_use]
pub fn compared(left: &Type, right: &Type) -> Option<Type> {
    let text = Type::class("String");
    if *left == text && *right == text {
        return Some(text);
    }
    if *left == Type::Def || *right == Type::Def {
        return Some(Type::Def);
    }
    if left.is_primitive() && right.is_primitive() {
        if *left == Type::Bool && *right == Type::Bool {
            return Some(Type::Bool);
        }
        return promoted_both(left, right, true);
    }
    Some(Type::class("Object"))
}

/// The type of a choice between two values.
#[must_use]
pub fn chosen(left: &Type, right: &Type) -> Option<Type> {
    if left == right {
        return Some(left.clone());
    }
    if *left == Type::Def || *right == Type::Def {
        return Some(Type::Def);
    }
    let (Type::Num(one), Type::Num(two)) = (left, right) else {
        return Some(Type::class("Object"));
    };
    let widest = *one.max(two);
    if widest >= Num::Int {
        return Some(Type::Num(widest));
    }
    let has_char = *one == Num::Char || *two == Num::Char;
    has_char.then_some(Type::INT)
}

/// What has to be done with a value to make it one of another type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cast {
    /// Nothing changes but the type: only its place is looked at.
    Same,
    /// A number becomes one of another type; nothing, which only a class can hold, is an error.
    Number(Num),
    /// The number in a boxed value becomes one of another boxed class; nothing stays nothing in Java's error only.
    Boxed(Num),
    /// The truth in a boxed value.
    Truth,
    CharToText,
    TextToChar,
    /// A value whose type is not known becomes one of this type.
    Def {
        to: Type,
        is_explicit: bool,
    },
    /// The value has to be of this type already.
    Check(Type),
}

/// The cast from `from` to `to`: `Ok(None)` when nothing has to be done, `Err` when there is none.
///
/// # Errors
///
/// The message of a cast that Painless does not have.
pub fn cast(
    from: &Type,
    to: &Type,
    is_explicit: bool,
    is_internal: bool,
) -> Result<Option<Cast>, String> {
    if from == to {
        return Ok(None);
    }
    let found = match (from, to) {
        (Type::Def, Type::Void) | (Type::Void, _) => None,
        (Type::Def, _) if to.is_class("java.lang.Object") => Some(Cast::Same),
        (Type::Def, _) => Some(Cast::Def {
            to: to.clone(),
            is_explicit,
        }),
        (_, Type::Def) => Some(Cast::Same),
        (Type::Bool, _) => {
            let is_box = to.is_class("java.lang.Boolean") || to.is_class("java.lang.Object");
            (is_box && is_internal).then_some(Cast::Same)
        }
        (Type::Num(num), _) => from_number(*num, to, is_explicit, is_internal),
        (_, Type::Bool) => {
            (from.is_class("java.lang.Boolean") && is_internal).then_some(Cast::Truth)
        }
        (_, Type::Num(Num::Char)) if from.is_class("java.lang.String") => {
            is_explicit.then_some(Cast::TextToChar)
        }
        (_, Type::Num(wide)) => from
            .boxed()
            .filter(|num| is_internal && num.widens_to(*wide))
            .map(|_| Cast::Number(*wide)),
        _ => from_class(from, to, is_explicit, is_internal),
    };
    found
        .map(Some)
        .ok_or_else(|| format!("Cannot cast from [{}] to [{}].", from.name(), to.name()))
}

fn from_number(num: Num, to: &Type, is_explicit: bool, is_internal: bool) -> Option<Cast> {
    if let Type::Num(wide) = to {
        return (is_explicit || num.widens_to(*wide)).then_some(Cast::Number(*wide));
    }
    if is_explicit && num == Num::Char && to.is_class("java.lang.String") {
        return Some(Cast::CharToText);
    }
    if !is_internal {
        return None;
    }
    if to.is_class("java.lang.Object") || to.is_class("java.lang.Number") {
        return Some(Cast::Same);
    }
    let wide = to.boxed().filter(|wide| num.widens_to(*wide))?;
    Some(if wide == num {
        Cast::Same
    } else {
        Cast::Number(wide)
    })
}

fn from_class(from: &Type, to: &Type, is_explicit: bool, is_internal: bool) -> Option<Cast> {
    if to.takes(from) {
        return Some(Cast::Same);
    }
    if let (Some(num), Some(wide), true) = (from.boxed(), to.boxed(), is_internal)
        && num.widens_to(wide)
    {
        return Some(Cast::Boxed(wide));
    }
    (is_explicit && from.takes(to)).then(|| Cast::Check(to.clone()))
}

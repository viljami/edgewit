//! What kind of resource a missing name was meant to be.

/// OpenSearch's `resource.type` for a missing index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceType {
    /// Index APIs.
    IndexOrAlias,
    /// Document APIs.
    IndexExpression,
    /// Missing aliases: `resource.id` lists them, and there is no `index`.
    Aliases,
}

impl ResourceType {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IndexOrAlias => "index_or_alias",
            Self::IndexExpression => "index_expression",
            Self::Aliases => "aliases",
        }
    }

    /// The type that [`Self::as_str`] gives as `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        [Self::IndexOrAlias, Self::IndexExpression, Self::Aliases]
            .into_iter()
            .find(|kind| kind.as_str() == name)
    }
}

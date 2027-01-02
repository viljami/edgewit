//! Variables whose names end with a name that somebody chose: whom a user may act as (ADR 0514), and the requests of the
//! security API that a role may not make (ADR 0515).

use toml::{Table, Value};

use super::{list, set};

const IMPERSONATION: Named = Named {
    key: "security.authcz.rest_impersonation_user",
    theirs: "plugins.security.authcz.rest_impersonation_user.",
    own: "EDGEWIT_SECURITY__AUTHCZ__REST_IMPERSONATION_USER__",
};
const DISABLED: Named = Named {
    key: "security.restapi_endpoints_disabled",
    theirs: "plugins.security.restapi.endpoints_disabled.",
    own: "EDGEWIT_SECURITY__RESTAPI_ENDPOINTS_DISABLED__",
};

/// A table of lists that variables fill.
struct Named {
    key: &'static str,
    /// The prefix of OpenSearch's variables.
    theirs: &'static str,
    /// The prefix of Edgewit's own, which give the name in lower case.
    own: &'static str,
}

impl Named {
    /// What the variables say, OpenSearch's first, by the rest of their names.
    fn given<'a>(&self, env: &'a [(String, String)]) -> Vec<(Given<'a>, Value)> {
        let of = |prefix: &'static str, given: fn(&'a str) -> Given<'a>| {
            env.iter().filter_map(move |(name, raw)| {
                Some((given(name.strip_prefix(prefix)?), list(raw, ',')))
            })
        };
        of(self.theirs, Given::Theirs)
            .chain(of(self.own, Given::Own))
            .collect()
    }

    /// The table as the file gives it.
    fn of_file(&self, table: &Table) -> Table {
        let mut parts = self.key.split('.');
        parts
            .try_fold(table, |at, part| at.get(part)?.as_table())
            .cloned()
            .unwrap_or_default()
    }

    fn put(&self, table: &mut Table, filled: Table) {
        if !filled.is_empty() {
            set(table, self.key, Value::Table(filled));
        }
    }
}

/// The end of a variable's name.
enum Given<'a> {
    Theirs(&'a str),
    Own(&'a str),
}

impl Given<'_> {
    fn name(&self) -> String {
        match self {
            Self::Theirs(name) => (*name).to_owned(),
            Self::Own(name) => name.to_lowercase(),
        }
    }

    /// The role and the endpoint. The name of a role may hold dots, that of an endpoint none.
    fn role_and_endpoint(&self) -> Option<(String, String)> {
        let (role, endpoint) = match self {
            Self::Theirs(name) => name.rsplit_once('.')?,
            Self::Own(name) => name.rsplit_once("__")?,
        };
        let role = match self {
            Self::Theirs(_) => role.to_owned(),
            Self::Own(_) => role.to_lowercase(),
        };
        Some((role, endpoint.to_uppercase()))
    }
}

/// Whether `name` is one of Edgewit's own of these variables.
pub(super) fn is_one(name: &str) -> bool {
    [IMPERSONATION, DISABLED]
        .iter()
        .any(|named| name.starts_with(named.own))
}

/// Sets what these variables say. What the file says stays unless a variable names the same.
pub(super) fn apply(env: &[(String, String)], table: &mut Table) {
    let mut users = IMPERSONATION.of_file(table);
    for (given, others) in IMPERSONATION.given(env) {
        users.insert(given.name(), others);
    }
    IMPERSONATION.put(table, users);

    let mut roles = DISABLED.of_file(table);
    for (given, methods) in DISABLED.given(env) {
        let Some((role, endpoint)) = given.role_and_endpoint() else {
            continue;
        };
        let role = roles
            .entry(role)
            .or_insert_with(|| Value::Table(Table::new()));
        if let Value::Table(endpoints) = role {
            endpoints.retain(|name, _| !name.eq_ignore_ascii_case(&endpoint));
            endpoints.insert(endpoint, methods);
        }
    }
    DISABLED.put(table, roles);
}

//! `SHOW TABLES LIKE` and `DESCRIBE TABLES LIKE ... [COLUMNS LIKE ...]` (ADR 0047).

use super::{Parser, Statement};
use crate::sql::SqlError;

impl Parser<'_> {
    /// The rest of `SHOW TABLES LIKE <pattern>`, or of `DESCRIBE`'s with `[COLUMNS LIKE <pattern>]`.
    pub(super) fn catalog(&mut self, describe: bool) -> Result<Statement, SqlError> {
        self.keyword("TABLES")?;
        self.keyword("LIKE")?;
        let tables = self.pattern()?;
        let statement = if !describe {
            Statement::ShowTables(tables)
        } else if self.take_keyword("COLUMNS") {
            self.keyword("LIKE")?;
            Statement::Describe {
                tables,
                columns: Some(self.pattern()?),
            }
        } else {
            Statement::Describe {
                tables,
                columns: None,
            }
        };
        self.end(statement)
    }
}

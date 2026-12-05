//! Closed sets of values as SQLite text.

use crate::model::{CheckStatus, CorrelationMode, JobKind};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

/// Reads as [`CorrelationMode::OnDemand`] when unknown (a database written by a newer version): what
/// such a text always meant, neither off nor automatic.
impl FromSql for CorrelationMode {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Ok(CorrelationMode::parse(value.as_str()?).unwrap_or(CorrelationMode::OnDemand))
    }
}

impl ToSql for CorrelationMode {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

/// Reads as [`CheckStatus::Unknown`] when unknown, as the interface always showed such a text.
impl FromSql for CheckStatus {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        Ok(CheckStatus::parse(value.as_str()?).unwrap_or(CheckStatus::Unknown))
    }
}

impl ToSql for CheckStatus {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

/// An unknown kind is an error: queries only select the kinds this version can run.
impl FromSql for JobKind {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = value.as_str()?;
        JobKind::parse(text).ok_or_else(|| FromSqlError::Other(format!("unknown job kind: {text}").into()))
    }
}

impl ToSql for JobKind {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(self.as_str().into())
    }
}

/// SQL list of job kinds, for `type IN (…)`.
pub(super) fn kind_list(kinds: impl IntoIterator<Item = JobKind>) -> String {
    let quoted: Vec<String> = kinds.into_iter().map(|k| format!("'{k}'")).collect();
    quoted.join(",")
}

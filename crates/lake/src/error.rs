//! Errors returned by the lake.
//!
//! The public surface deliberately exposes one small enum instead of an error
//! crate, so callers (the Studio HTTP server, pipelines, streams) can turn any
//! failure into `LakeError::message()` without caring which layer produced it.
//! Conversions from `std::io`, `serde_json`, arrow and parquet errors keep the
//! internal code readable while never leaking those crates into the contract.

use std::fmt;

/// Every fallible lake operation returns this type.
#[derive(Debug)]
pub enum LakeError {
    /// Filesystem failure while reading or writing the warehouse.
    Io(std::io::Error),
    /// Malformed JSON in a Delta log commit or a metadata action.
    Json(serde_json::Error),
    /// Arrow record-batch / schema failure.
    Arrow(String),
    /// Parquet reader or writer failure.
    Parquet(String),
    /// SQL parsing or semantic failure.
    Sql(String),
    /// A database, table or log version was not found.
    NotFound(String),
    /// A database or table already exists.
    AlreadyExists(String),
    /// Invalid identifier, schema, value or log contents.
    Invalid(String),
}

impl LakeError {
    /// A human-readable message, identical to the `Display` representation.
    ///
    /// This is the method the Studio uses when serialising errors as
    /// `{ "error": "..." }`; it is stable and never includes a backtrace.
    pub fn message(&self) -> String {
        self.to_string()
    }

    pub(crate) fn sql(msg: impl Into<String>) -> Self {
        LakeError::Sql(msg.into())
    }

    pub(crate) fn invalid(msg: impl Into<String>) -> Self {
        LakeError::Invalid(msg.into())
    }

    pub(crate) fn not_found(msg: impl Into<String>) -> Self {
        LakeError::NotFound(msg.into())
    }
}

impl fmt::Display for LakeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LakeError::Io(err) => write!(f, "I/O error: {err}"),
            LakeError::Json(err) => write!(f, "JSON error: {err}"),
            LakeError::Arrow(msg) => write!(f, "Arrow error: {msg}"),
            LakeError::Parquet(msg) => write!(f, "Parquet error: {msg}"),
            LakeError::Sql(msg) => write!(f, "SQL error: {msg}"),
            LakeError::NotFound(msg) => write!(f, "not found: {msg}"),
            LakeError::AlreadyExists(msg) => write!(f, "already exists: {msg}"),
            LakeError::Invalid(msg) => write!(f, "invalid: {msg}"),
        }
    }
}

impl std::error::Error for LakeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            LakeError::Io(err) => Some(err),
            LakeError::Json(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for LakeError {
    fn from(value: std::io::Error) -> Self {
        LakeError::Io(value)
    }
}

impl From<serde_json::Error> for LakeError {
    fn from(value: serde_json::Error) -> Self {
        LakeError::Json(value)
    }
}

impl From<arrow_schema::ArrowError> for LakeError {
    fn from(value: arrow_schema::ArrowError) -> Self {
        LakeError::Arrow(value.to_string())
    }
}

impl From<parquet::errors::ParquetError> for LakeError {
    fn from(value: parquet::errors::ParquetError) -> Self {
        LakeError::Parquet(value.to_string())
    }
}

impl From<sqlparser::parser::ParserError> for LakeError {
    fn from(value: sqlparser::parser::ParserError) -> Self {
        LakeError::Sql(value.to_string())
    }
}

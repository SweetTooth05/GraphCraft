//! GraphCraft Fabric's local data lake.
//!
//! This crate is a small, real Delta Lake warehouse:
//!
//! * every table lives at `warehouse/<database>/<table>/`;
//! * data is Apache Parquet, written with Arrow;
//! * commits are JSON Lines files in `_delta_log/00000000000000000000.json`;
//! * version 0 contains `commitInfo`, `protocol` and `metaData`, later versions
//!   contain `add`/`remove` actions;
//! * commits are published by creating the next numbered log file with
//!   `create_new`, after the Parquet file is closed. A version is never
//!   overwritten, and concurrent writers retry at the next version.
//!
//! The public surface is intentionally compact: [`Lake`] for storage/catalog
//! operations, [`evaluate`] and [`truthy`] for pipeline expressions, and the
//! shared value types ([`TableSchema`], [`QueryResult`], ...). Values on the wire
//! are `serde_json::Value`; dates are `YYYY-MM-DD` and timestamps are RFC 3339
//! UTC strings.
//!
//! Checkpoints are not written. A directory that still has log version 0 is
//! replayed in full, ignoring any checkpoint files; a checkpoint without the
//! early log versions is rejected rather than silently producing a partial
//! table.

mod catalog;
mod error;
pub mod expr;
mod schema;
mod sql;
mod storage;

pub use catalog::Lake;
pub use error::LakeError;
pub use expr::{evaluate, truthy};
pub use schema::{
    AppendResult, ColumnDef, ColumnInfo, DataType, QueryResult, TableData, TableInfo, TableSchema,
};

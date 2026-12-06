//! Catalog operations and the public [`Lake`] handle.
//!
//! A lake is a directory:
//!
//! ```text
//! <root>/warehouse/<database>/<table>/_delta_log/...
//! ```
//!
//! Databases are plain directories, so `SHOW DATABASES` and the Studio tree are
//! cheap. Tables are discovered by the presence of `_delta_log`. Writers are
//! serialised inside one process with a mutex and across processes by Delta's
//! `create_new` version rule.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use crate::error::LakeError;
use crate::schema::{AppendResult, TableData, TableInfo, TableSchema};
use crate::storage::{
    self, WriteMode, format_last_commit, now_millis, read_state, validate_identifier,
};

/// A local warehouse. Cheap to hold; writes are serialised internally.
pub struct Lake {
    root: PathBuf,
    // Serialises in-process commits and state reads. External Delta writers are
    // handled by the log protocol rather than this lock.
    write_lock: Mutex<()>,
}

impl fmt::Debug for Lake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lake").field("root", &self.root).finish()
    }
}

impl Lake {
    /// Open (and create, if needed) a lake rooted at `root`.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, LakeError> {
        let root = root.into();
        if root.exists() && !root.is_dir() {
            return Err(LakeError::invalid(format!(
                "lake root '{}' is not a directory",
                root.display()
            )));
        }
        fs::create_dir_all(&root)?;
        fs::create_dir_all(root.join("warehouse"))?;
        Ok(Lake {
            root,
            write_lock: Mutex::new(()),
        })
    }

    /// The root directory this lake was opened with.
    pub fn root(&self) -> &Path {
        &self.root
    }

    fn warehouse(&self) -> PathBuf {
        self.root.join("warehouse")
    }

    fn guard(&self) -> Result<MutexGuard<'_, ()>, LakeError> {
        self.write_lock
            .lock()
            .map_err(|_| LakeError::invalid("lake write lock was poisoned by an earlier panic"))
    }

    /// Database names in sorted order.
    pub fn databases(&self) -> Result<Vec<String>, LakeError> {
        let warehouse = self.warehouse();
        if !warehouse.is_dir() {
            return Ok(Vec::new());
        }
        let mut names = Vec::new();
        for entry in fs::read_dir(&warehouse)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && let Some(name) = entry.file_name().to_str()
                && !name.starts_with('.')
            {
                names.push(name.to_string());
            }
        }
        names.sort();
        Ok(names)
    }

    /// Create a database directory. Idempotent, so workspace seeding can call it
    /// every start without special-casing "exists".
    pub fn create_database(&self, db: &str) -> Result<(), LakeError> {
        validate_identifier(db, "database")?;
        fs::create_dir_all(self.warehouse().join(db))?;
        Ok(())
    }

    /// All tables in a database, with catalog information.
    pub fn tables(&self, db: &str) -> Result<Vec<TableInfo>, LakeError> {
        validate_identifier(db, "database")?;
        let db_path = self.warehouse().join(db);
        if !db_path.is_dir() {
            return Err(LakeError::not_found(format!(
                "database '{db}' does not exist"
            )));
        }
        let _guard = self.guard()?;
        let mut tables = Vec::new();
        for entry in fs::read_dir(&db_path)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let table_name = match entry.file_name().to_str() {
                Some(name) => name.to_string(),
                None => continue,
            };
            if table_name.starts_with('.') {
                continue;
            }
            let path = entry.path();
            if !path.join("_delta_log").is_dir() {
                continue;
            }
            tables.push(self.load_info(db, &table_name, &path)?);
        }
        tables.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(tables)
    }

    /// Whether a table's Delta log exists.
    pub fn table_exists(&self, db: &str, table: &str) -> bool {
        if validate_identifier(db, "database").is_err()
            || validate_identifier(table, "table").is_err()
        {
            return false;
        }
        // Keep the answer consistent with in-process commits, which hold this
        // lock until the log file is fully written.
        let _guard = self.write_lock.lock().ok();
        self.table_path(db, table).join("_delta_log").is_dir()
    }

    /// Create a new Delta table with the supplied schema.
    pub fn create_table(
        &self,
        db: &str,
        table: &str,
        schema: TableSchema,
    ) -> Result<TableInfo, LakeError> {
        validate_identifier(db, "database")?;
        validate_identifier(table, "table")?;
        self.create_database(db)?;
        let path = self.table_path(db, table);
        if path.join("_delta_log").is_dir() {
            return Err(LakeError::AlreadyExists(format!(
                "table '{db}.{table}' already exists"
            )));
        }
        fs::create_dir_all(&path)?;
        let _guard = self.guard()?;
        storage::create_table(&path, &schema)?;
        self.load_info(db, table, &path)
    }

    /// Drop a table and every file beneath its directory.
    pub fn drop_table(&self, db: &str, table: &str) -> Result<(), LakeError> {
        validate_identifier(db, "database")?;
        validate_identifier(table, "table")?;
        let db_path = self.warehouse().join(db);
        if !db_path.is_dir() {
            return Err(LakeError::not_found(format!(
                "database '{db}' does not exist"
            )));
        }
        let path = self.table_path(db, table);
        if !path.join("_delta_log").is_dir() {
            return Err(LakeError::not_found(format!(
                "table '{db}.{table}' does not exist"
            )));
        }
        let _guard = self.guard()?;
        fs::remove_dir_all(&path)?;
        Ok(())
    }

    /// The schema of the latest table version.
    pub fn describe(&self, db: &str, table: &str) -> Result<TableSchema, LakeError> {
        let path = self.checked_table_path(db, table)?;
        let _guard = self.guard()?;
        Ok(read_state(&path, None)?.schema)
    }

    /// Catalog information: schema, version, row count, size and last commit.
    pub fn info(&self, db: &str, table: &str) -> Result<TableInfo, LakeError> {
        let path = self.checked_table_path(db, table)?;
        let _guard = self.guard()?;
        self.load_info(db, table, &path)
    }

    /// Latest committed log version.
    pub fn version(&self, db: &str, table: &str) -> Result<u64, LakeError> {
        let path = self.checked_table_path(db, table)?;
        let _guard = self.guard()?;
        Ok(read_state(&path, None)?.version)
    }

    /// Append rows. Values are coerced to the table's column types.
    pub fn append(
        &self,
        db: &str,
        table: &str,
        rows: Vec<Vec<serde_json::Value>>,
    ) -> Result<AppendResult, LakeError> {
        self.write(db, table, rows, WriteMode::Append)
    }

    /// Replace all rows. Old files are logged as `remove` actions and remain on
    /// disk so older versions stay readable.
    pub fn overwrite(
        &self,
        db: &str,
        table: &str,
        rows: Vec<Vec<serde_json::Value>>,
    ) -> Result<AppendResult, LakeError> {
        self.write(db, table, rows, WriteMode::Overwrite)
    }

    fn write(
        &self,
        db: &str,
        table: &str,
        rows: Vec<Vec<serde_json::Value>>,
        mode: WriteMode,
    ) -> Result<AppendResult, LakeError> {
        let path = self.checked_table_path(db, table)?;
        let _guard = self.guard()?;
        let state = read_state(&path, None)?;
        let (rows, version, files) = storage::write_rows(&path, &state.schema, rows, mode)?;
        Ok(AppendResult {
            rows,
            version,
            files,
        })
    }

    /// Read every row of the latest version.
    pub fn read(&self, db: &str, table: &str) -> Result<TableData, LakeError> {
        self.read_inner(db, table, None, None)
    }

    /// Read at most `limit` rows. A limit of zero returns the schema and version
    /// with no rows.
    pub fn read_limit(&self, db: &str, table: &str, limit: usize) -> Result<TableData, LakeError> {
        self.read_inner(db, table, Some(limit), None)
    }

    /// Read a historical version of the table (Delta time travel by version).
    pub fn read_version(
        &self,
        db: &str,
        table: &str,
        version: u64,
    ) -> Result<TableData, LakeError> {
        self.read_inner(db, table, None, Some(version))
    }

    fn read_inner(
        &self,
        db: &str,
        table: &str,
        limit: Option<usize>,
        version: Option<u64>,
    ) -> Result<TableData, LakeError> {
        let path = self.checked_table_path(db, table)?;
        let _guard = self.guard()?;
        let state = read_state(&path, version)?;
        let rows = storage::read_rows(&path, &state, limit)?;
        Ok(TableData {
            schema: state.schema,
            version: state.version,
            rows,
        })
    }

    /// Run a single SQL statement (or `SHOW TABLES` / `DESCRIBE`).
    pub fn query(&self, sql: &str, max_rows: usize) -> Result<crate::QueryResult, LakeError> {
        crate::sql::execute(self, sql, max_rows)
    }

    /// The directory of a table, whether or not it exists.
    pub fn table_path(&self, db: &str, table: &str) -> PathBuf {
        self.warehouse().join(db).join(table)
    }

    pub(crate) fn checked_table_path(&self, db: &str, table: &str) -> Result<PathBuf, LakeError> {
        validate_identifier(db, "database")?;
        validate_identifier(table, "table")?;
        if !self.warehouse().join(db).is_dir() {
            return Err(LakeError::not_found(format!(
                "database '{db}' does not exist"
            )));
        }
        let path = self.table_path(db, table);
        if !path.join("_delta_log").is_dir() {
            return Err(LakeError::not_found(format!(
                "table '{db}.{table}' does not exist"
            )));
        }
        Ok(path)
    }

    fn load_info(&self, db: &str, table: &str, path: &Path) -> Result<TableInfo, LakeError> {
        let state = read_state(path, None)?;
        let row_count = state.files.iter().map(|file| file.rows).sum();
        let size_bytes = state.files.iter().map(|file| file.size).sum();
        Ok(TableInfo {
            database: db.to_string(),
            name: table.to_string(),
            schema: state.schema,
            version: state.version,
            row_count,
            size_bytes,
            updated_at: if state.last_commit_at > 0 {
                state.last_commit_at
            } else {
                now_millis()
            },
            last_commit: Some(format_last_commit(
                state.version,
                &state.last_operation,
                state.last_commit_at,
            )),
        })
    }
}

//! Durable local event streams for GraphCraft.
//!
//! A stream is a directory under `<lake-root>/streams/<name>/` holding:
//!
//! * `state.json` — the immutable spec plus the committed sequence watermark
//!   and a small ring of recent events for the live tail.
//! * `wal.jsonl` — one JSON object per uncommitted event. Every `push` writes
//!   and `fsync`s this file before it returns, so an acknowledged event is on
//!   disk even if the process dies immediately afterwards.
//!
//! A single background thread flushes due streams every 100 ms. A flush takes
//! at most `max_batch` events from the head of the WAL, coerces them to the
//! target table schema, appends them to the Delta table, checkpoints the
//! committed watermark in `state.json`, and finally rewrites the WAL with the
//! remainder. If the process crashes between the Delta append and the WAL
//! rewrite the next flush can re-append the batch: the guarantee is
//! at-least-once, exactly as the architecture contract allows.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use graphcraft_lake::{AppendResult, ColumnDef, DataType, Lake, LakeError, TableSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// How many events the live tail keeps in memory (and persists for reopen).
const RING_CAPACITY: usize = 500;
/// Default time between automatic flushes when a spec does not ask for one.
const DEFAULT_FLUSH_INTERVAL_MS: u64 = 750;
/// Default maximum number of events committed in one Delta append.
const DEFAULT_MAX_BATCH: usize = 500;
/// How often the background thread scans for streams that are due.
const FLUSHER_TICK: Duration = Duration::from_millis(100);

/// Error returned by every fallible stream operation.
#[derive(Debug, Clone)]
pub struct StreamError {
    message: String,
}

impl StreamError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// A human-readable message. Stable and free of backtraces.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for StreamError {}

impl From<std::io::Error> for StreamError {
    fn from(value: std::io::Error) -> Self {
        Self::new(format!("I/O error: {value}"))
    }
}

impl From<serde_json::Error> for StreamError {
    fn from(value: serde_json::Error) -> Self {
        Self::new(format!("JSON error: {value}"))
    }
}

impl From<LakeError> for StreamError {
    fn from(value: LakeError) -> Self {
        Self::new(value.message())
    }
}

/// Specification for a stream that does not exist yet.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewStream {
    pub name: String,
    pub database: String,
    pub table: String,
    /// Event fields **without** the `_ingest_ts` / `_stream` metadata columns.
    pub schema: TableSchema,
    #[serde(default = "default_flush_interval_ms")]
    pub flush_interval_ms: u64,
    #[serde(default = "default_max_batch")]
    pub max_batch: usize,
}

impl Default for NewStream {
    fn default() -> Self {
        Self {
            name: String::new(),
            database: String::new(),
            table: String::new(),
            schema: TableSchema::new(Vec::new()),
            flush_interval_ms: DEFAULT_FLUSH_INTERVAL_MS,
            max_batch: DEFAULT_MAX_BATCH,
        }
    }
}

impl NewStream {
    /// Build a stream spec with the documented defaults (750 ms, 500 events).
    pub fn new(
        name: impl Into<String>,
        database: impl Into<String>,
        table: impl Into<String>,
        schema: TableSchema,
    ) -> Self {
        Self {
            name: name.into(),
            database: database.into(),
            table: table.into(),
            schema,
            flush_interval_ms: DEFAULT_FLUSH_INTERVAL_MS,
            max_batch: DEFAULT_MAX_BATCH,
        }
    }
}

/// The durable, immutable part of a stream definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamSpec {
    pub name: String,
    pub database: String,
    pub table: String,
    pub schema: TableSchema,
    pub flush_interval_ms: u64,
    pub max_batch: usize,
    pub created_at: i64,
}

/// Current counters and health of a stream.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamStatus {
    pub spec: StreamSpec,
    pub pending: usize,
    pub total_events: u64,
    pub committed_events: u64,
    pub last_flush_at: Option<i64>,
    pub last_error: Option<String>,
    pub target_version: u64,
}

/// One event in the live tail.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamEvent {
    pub seq: u64,
    pub at: i64,
    pub event: Value,
}

/// Result of accepting a batch of events.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushResult {
    pub accepted: usize,
    pub pending: usize,
    pub seq_from: u64,
    pub seq_to: u64,
}

/// Runtime handle. Dropping it stops the background flusher.
pub struct StreamRuntime {
    inner: Arc<Inner>,
}

struct Inner {
    lake: Lake,
    streams_root: PathBuf,
    streams: Mutex<HashMap<String, StreamState>>,
    stop: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

struct StreamState {
    spec: StreamSpec,
    /// Event schema plus `_ingest_ts` and `_stream`, in the order rows are built.
    target: TableSchema,
    pending: VecDeque<StreamEvent>,
    recent: VecDeque<StreamEvent>,
    next_seq: u64,
    committed_seq: u64,
    total_events: u64,
    committed_events: u64,
    last_flush_at: Option<i64>,
    last_attempt_at: Option<i64>,
    last_error: Option<String>,
    target_version: u64,
}

impl StreamState {
    fn status_base(&self) -> StreamStatus {
        StreamStatus {
            spec: self.spec.clone(),
            pending: self.pending.len(),
            total_events: self.total_events,
            committed_events: self.committed_events,
            last_flush_at: self.last_flush_at,
            last_error: self.last_error.clone(),
            target_version: self.target_version,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredSpec {
    name: String,
    database: String,
    table: String,
    /// Delta schema JSON, so we never depend on the lake's serde derives.
    schema: Value,
    flush_interval_ms: u64,
    max_batch: usize,
    created_at: i64,
}

impl StoredSpec {
    fn from_spec(spec: &StreamSpec) -> Self {
        Self {
            name: spec.name.clone(),
            database: spec.database.clone(),
            table: spec.table.clone(),
            schema: spec.schema.to_delta_json(),
            flush_interval_ms: spec.flush_interval_ms,
            max_batch: spec.max_batch,
            created_at: spec.created_at,
        }
    }

    fn into_spec(self) -> Result<StreamSpec, StreamError> {
        let schema = TableSchema::from_delta_json(&self.schema)?;
        Ok(StreamSpec {
            name: self.name,
            database: self.database,
            table: self.table,
            schema,
            flush_interval_ms: self.flush_interval_ms.max(1),
            max_batch: self.max_batch.max(1),
            created_at: self.created_at,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct StoredState {
    spec: StoredSpec,
    #[serde(default)]
    committed_seq: u64,
    #[serde(default = "one")]
    next_seq: u64,
    #[serde(default)]
    committed_events: u64,
    #[serde(default)]
    total_events: u64,
    #[serde(default)]
    last_flush_at: Option<i64>,
    #[serde(default)]
    last_error: Option<String>,
    #[serde(default)]
    target_version: u64,
    #[serde(default)]
    recent: Vec<StreamEvent>,
}

fn one() -> u64 {
    1
}

fn default_flush_interval_ms() -> u64 {
    DEFAULT_FLUSH_INTERVAL_MS
}

fn default_max_batch() -> usize {
    DEFAULT_MAX_BATCH
}

#[derive(Debug, Serialize, Deserialize)]
struct WalRecord {
    seq: u64,
    at: i64,
    event: Value,
}

impl StreamRuntime {
    /// Open the stream runtime for a lake. Creates `<root>/streams` and starts
    /// the background flusher.
    pub fn open(lake: Lake) -> Result<Self, StreamError> {
        let streams_root = lake.root().join("streams");
        Self::open_at(lake, streams_root)
    }

    /// Open with the stream state directory outside the Delta warehouse (so
    /// `streams/` is not mistaken for a database catalog). Studio uses this.
    pub fn open_at(lake: Lake, streams_root: impl Into<PathBuf>) -> Result<Self, StreamError> {
        let streams_root = streams_root.into();
        fs::create_dir_all(&streams_root)?;

        let mut streams = HashMap::new();
        for entry in fs::read_dir(&streams_root)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let dir = entry.path();
            let state_file = dir.join("state.json");
            let raw = match fs::read_to_string(&state_file) {
                Ok(raw) => raw,
                Err(_) => continue,
            };
            let stored: StoredState = match serde_json::from_str(&raw) {
                Ok(stored) => stored,
                Err(_) => {
                    // A half-written or older state file must not stop the whole
                    // runtime from opening; skip the stream and keep the rest.
                    continue;
                }
            };
            match load_state(&lake, &dir, stored) {
                Ok((name, state)) => {
                    streams.insert(name, state);
                }
                Err(_) => continue,
            }
        }

        let inner = Arc::new(Inner {
            lake,
            streams_root,
            streams: Mutex::new(streams),
            stop: AtomicBool::new(false),
            thread: Mutex::new(None),
        });
        let handle = {
            let inner = Arc::clone(&inner);
            thread::Builder::new()
                .name("graphcraft-streams".to_string())
                .spawn(move || flusher_loop(inner))?
        };
        *inner
            .thread
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(handle);

        Ok(Self { inner })
    }

    /// The lake the streams commit into.
    pub fn lake(&self) -> &Lake {
        &self.inner.lake
    }

    /// Every known stream, sorted by name.
    pub fn list(&self) -> Result<Vec<StreamStatus>, StreamError> {
        let mut statuses = {
            let streams = self
                .inner
                .streams
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            streams
                .values()
                .map(StreamState::status_base)
                .collect::<Vec<_>>()
        };
        for status in &mut statuses {
            status.target_version = self
                .inner
                .lake
                .version(&status.spec.database, &status.spec.table)
                .unwrap_or(status.target_version);
        }
        statuses.sort_by(|a, b| a.spec.name.cmp(&b.spec.name));
        Ok(statuses)
    }

    /// Create a stream and its target table if the table is missing.
    pub fn create(&self, mut spec: NewStream) -> Result<StreamStatus, StreamError> {
        validate_name(&spec.name)?;
        if spec.database.trim().is_empty() || spec.table.trim().is_empty() {
            return Err(StreamError::new(
                "stream database and table names must not be empty",
            ));
        }
        spec.flush_interval_ms = if spec.flush_interval_ms == 0 {
            DEFAULT_FLUSH_INTERVAL_MS
        } else {
            spec.flush_interval_ms.max(1)
        };
        spec.max_batch = if spec.max_batch == 0 {
            DEFAULT_MAX_BATCH
        } else {
            spec.max_batch.max(1)
        };
        if spec.schema.columns.is_empty() {
            return Err(StreamError::new(
                "stream schema must contain at least one event column",
            ));
        }

        let mut streams = self
            .inner
            .streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if streams.contains_key(&spec.name) {
            return Err(StreamError::new(format!(
                "stream \"{}\" already exists",
                spec.name
            )));
        }

        let target = target_schema(&spec.schema);
        self.ensure_target(&spec.database, &spec.table, &target)?;

        let stream_spec = StreamSpec {
            name: spec.name.clone(),
            database: spec.database.clone(),
            table: spec.table.clone(),
            schema: spec.schema.clone(),
            flush_interval_ms: spec.flush_interval_ms,
            max_batch: spec.max_batch,
            created_at: now_ms(),
        };
        let dir = stream_dir(&self.inner.streams_root, &spec.name);
        fs::create_dir_all(&dir)?;
        let target_version = self
            .inner
            .lake
            .version(&stream_spec.database, &stream_spec.table)
            .unwrap_or(0);
        let state = StreamState {
            spec: stream_spec,
            target,
            pending: VecDeque::new(),
            recent: VecDeque::new(),
            next_seq: 1,
            committed_seq: 0,
            total_events: 0,
            committed_events: 0,
            last_flush_at: None,
            // Wait one interval before the first automatic flush, so a normal
            // create/push/drop test (or a just-created stream) is deterministic.
            last_attempt_at: Some(now_ms()),
            last_error: None,
            target_version,
        };
        write_state(&dir, &state)?;
        streams.insert(spec.name.clone(), state);
        drop(streams);
        self.status(&spec.name)
    }

    /// Current counters for one stream.
    pub fn status(&self, name: &str) -> Result<StreamStatus, StreamError> {
        validate_name(name)?;
        let mut status = {
            let streams = self
                .inner
                .streams
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            streams
                .get(name)
                .ok_or_else(|| unknown(name))?
                .status_base()
        };
        status.target_version = self
            .inner
            .lake
            .version(&status.spec.database, &status.spec.table)
            .unwrap_or(status.target_version);
        Ok(status)
    }

    /// Durably accept a batch of events. Each event must be a JSON object.
    pub fn push(&self, name: &str, events: Vec<Value>) -> Result<PushResult, StreamError> {
        validate_name(name)?;
        for (index, event) in events.iter().enumerate() {
            if !event.is_object() {
                return Err(StreamError::new(format!(
                    "event {index} for stream \"{name}\" is not a JSON object"
                )));
            }
        }

        let mut streams = self
            .inner
            .streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = streams.get_mut(name).ok_or_else(|| unknown(name))?;
        if events.is_empty() {
            return Ok(PushResult {
                accepted: 0,
                pending: state.pending.len(),
                seq_from: state.next_seq,
                seq_to: state.next_seq.saturating_sub(1),
            });
        }

        let at = now_ms();
        let mut records = Vec::with_capacity(events.len());
        let mut seq = state.next_seq;
        for event in events {
            records.push(WalRecord { seq, at, event });
            seq += 1;
        }
        append_wal(&stream_dir(&self.inner.streams_root, name), &records)?;

        let accepted = records.len();
        let seq_from = records[0].seq;
        let seq_to = records[records.len() - 1].seq;
        for record in records {
            state.next_seq = record.seq + 1;
            state.total_events += 1;
            let event = StreamEvent {
                seq: record.seq,
                at: record.at,
                event: record.event,
            };
            state.pending.push_back(event.clone());
            state.recent.push_back(event);
            while state.recent.len() > RING_CAPACITY {
                state.recent.pop_front();
            }
        }
        Ok(PushResult {
            accepted,
            pending: state.pending.len(),
            seq_from,
            seq_to,
        })
    }

    /// The live tail, oldest first, with sequence strictly greater than
    /// `after_seq`.
    pub fn recent(
        &self,
        name: &str,
        after_seq: u64,
        limit: usize,
    ) -> Result<Vec<StreamEvent>, StreamError> {
        validate_name(name)?;
        if limit == 0 {
            return Ok(Vec::new());
        }
        let streams = self
            .inner
            .streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = streams.get(name).ok_or_else(|| unknown(name))?;
        Ok(state
            .recent
            .iter()
            .filter(|event| event.seq > after_seq)
            .take(limit)
            .cloned()
            .collect())
    }

    /// Commit one micro-batch to Delta now, regardless of the flush interval.
    pub fn flush(&self, name: &str) -> Result<AppendResult, StreamError> {
        validate_name(name)?;
        let mut streams = self
            .inner
            .streams
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = streams.get_mut(name).ok_or_else(|| unknown(name))?;
        state.last_attempt_at = Some(now_ms());
        match flush_locked(&self.inner.lake, &self.inner.streams_root, state) {
            Ok(result) => Ok(result),
            Err(err) => {
                state.last_error = Some(err.message().to_string());
                Err(err)
            }
        }
    }

    /// Remove a stream directory and stop ingesting into it. The target Delta
    /// table is left untouched.
    pub fn delete(&self, name: &str) -> Result<(), StreamError> {
        validate_name(name)?;
        {
            let mut streams = self
                .inner
                .streams
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if streams.remove(name).is_none() {
                return Err(unknown(name));
            }
        }
        let dir = stream_dir(&self.inner.streams_root, name);
        match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err.into()),
        }
    }

    fn ensure_target(
        &self,
        database: &str,
        table: &str,
        target: &TableSchema,
    ) -> Result<(), StreamError> {
        let databases = self.inner.lake.databases()?;
        if !databases.iter().any(|db| db == database) {
            self.inner.lake.create_database(database)?;
        }
        if !self.inner.lake.table_exists(database, table) {
            self.inner
                .lake
                .create_table(database, table, target.clone())?;
        }
        Ok(())
    }
}

impl Drop for StreamRuntime {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        let handle = self
            .inner
            .thread
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

fn unknown(name: &str) -> StreamError {
    StreamError::new(format!("unknown stream \"{name}\""))
}

fn validate_name(name: &str) -> Result<(), StreamError> {
    if name.is_empty() {
        return Err(StreamError::new("stream name must not be empty"));
    }
    if name.len() > 128 {
        return Err(StreamError::new(
            "stream name must be at most 128 characters",
        ));
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
    {
        return Err(StreamError::new(format!(
            "stream name \"{name}\" may only contain letters, digits, '_' and '-'"
        )));
    }
    Ok(())
}

fn stream_dir(root: &Path, name: &str) -> PathBuf {
    root.join(name)
}

fn wal_path(dir: &Path) -> PathBuf {
    dir.join("wal.jsonl")
}

fn state_path(dir: &Path) -> PathBuf {
    dir.join("state.json")
}

fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// Timestamps on the Delta wire are RFC 3339 UTC.
fn now_timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Micros, true)
}

/// Append events to the WAL and `fsync` before returning. On a partial write we
/// truncate the file back to its previous length so the WAL always contains only
/// complete lines.
fn append_wal(dir: &Path, records: &[WalRecord]) -> Result<(), StreamError> {
    fs::create_dir_all(dir)?;
    let path = wal_path(dir);
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    let previous_len = file.metadata()?.len();
    // If a crash left a partial final line, separate it so the new intact
    // records are not glued to the torn bytes (the torn line is skipped on
    // replay, but the new records must remain readable).
    let mut separate_partial = false;
    if previous_len > 0
        && let Ok(mut probe) = File::open(&path)
        && probe.seek(SeekFrom::End(-1)).is_ok()
    {
        let mut last = [0u8; 1];
        if probe.read_exact(&mut last).is_ok() && last[0] != b'\n' {
            separate_partial = true;
        }
    }
    let mut buffer = String::new();
    if separate_partial {
        buffer.push('\n');
    }
    for record in records {
        buffer.push_str(&serde_json::to_string(record)?);
        buffer.push('\n');
    }
    let write_result = (|| -> std::io::Result<()> {
        file.write_all(buffer.as_bytes())?;
        file.sync_data()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = file.set_len(previous_len);
        let _ = file.sync_data();
        return Err(err.into());
    }
    Ok(())
}

/// Read all intact WAL lines. Malformed lines are ignored: a torn write must not
/// make the stream unusable, and every intact line remains replayable.
fn read_wal(path: &Path) -> Result<Vec<WalRecord>, StreamError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut by_seq = BTreeMap::new();
    for line in BufReader::new(file).lines() {
        // A torn write can leave invalid UTF-8 or partial JSON; skip it and
        // keep every intact line replayable.
        let Ok(line) = line else {
            continue;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(record) = serde_json::from_str::<WalRecord>(trimmed) {
            by_seq.insert(record.seq, record);
        }
    }
    Ok(by_seq.into_values().collect())
}

/// Replace the WAL with exactly the given pending events (which are already in
/// sequence order).
fn rewrite_wal(dir: &Path, pending: &VecDeque<StreamEvent>) -> Result<(), StreamError> {
    let path = wal_path(dir);
    let tmp = dir.join("wal.jsonl.tmp");
    let mut file = File::create(&tmp)?;
    for event in pending {
        let record = WalRecord {
            seq: event.seq,
            at: event.at,
            event: event.event.clone(),
        };
        serde_json::to_writer(&mut file, &record)?;
        file.write_all(b"\n")?;
    }
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, &path)?;
    Ok(())
}

fn write_json_atomic(path: &Path, value: &impl Serialize) -> Result<(), StreamError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = File::create(&tmp)?;
    serde_json::to_writer_pretty(&mut file, value)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)?;
    Ok(())
}

fn write_state(dir: &Path, state: &StreamState) -> Result<(), StreamError> {
    let stored = StoredState {
        spec: StoredSpec::from_spec(&state.spec),
        committed_seq: state.committed_seq,
        next_seq: state.next_seq,
        committed_events: state.committed_events,
        total_events: state.total_events,
        last_flush_at: state.last_flush_at,
        last_error: state.last_error.clone(),
        target_version: state.target_version,
        recent: state.recent.iter().cloned().collect(),
    };
    write_json_atomic(&state_path(dir), &stored)
}

fn load_state(
    lake: &Lake,
    dir: &Path,
    stored: StoredState,
) -> Result<(String, StreamState), StreamError> {
    let spec = stored.spec.into_spec()?;
    let target = target_schema(&spec.schema);
    let wal = read_wal(&wal_path(dir))?;

    let pending_records: Vec<WalRecord> = wal
        .into_iter()
        .filter(|record| record.seq > stored.committed_seq)
        .collect();

    let mut pending = VecDeque::new();
    let mut recent_by_seq: BTreeMap<u64, StreamEvent> = BTreeMap::new();
    for event in stored.recent {
        recent_by_seq.insert(event.seq, event);
    }
    let mut max_seq = stored.committed_seq.max(stored.next_seq.saturating_sub(1));
    for record in pending_records {
        max_seq = max_seq.max(record.seq);
        let event = StreamEvent {
            seq: record.seq,
            at: record.at,
            event: record.event,
        };
        recent_by_seq.insert(event.seq, event.clone());
        pending.push_back(event);
    }

    // Keep the highest sequence numbers, oldest first.
    let mut recent: Vec<StreamEvent> = recent_by_seq.into_values().collect();
    if recent.len() > RING_CAPACITY {
        recent = recent.split_off(recent.len() - RING_CAPACITY);
    }

    let committed_events = stored.committed_events;
    let total_events = stored
        .total_events
        .max(committed_events + pending.len() as u64);
    let target_version = lake
        .version(&spec.database, &spec.table)
        .unwrap_or(stored.target_version);

    Ok((
        spec.name.clone(),
        StreamState {
            spec,
            target,
            pending,
            recent: recent.into(),
            next_seq: max_seq + 1,
            committed_seq: stored.committed_seq,
            total_events,
            committed_events,
            last_flush_at: stored.last_flush_at,
            last_attempt_at: Some(now_ms()),
            last_error: stored.last_error,
            target_version,
        },
    ))
}

fn flusher_loop(inner: Arc<Inner>) {
    loop {
        if inner.stop.load(Ordering::Relaxed) {
            break;
        }
        thread::sleep(FLUSHER_TICK);
        if inner.stop.load(Ordering::Relaxed) {
            break;
        }

        let mut streams = match inner.streams.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let now = now_ms();
        for state in streams.values_mut() {
            if state.pending.is_empty() {
                continue;
            }
            let interval = state.spec.flush_interval_ms.max(1) as i64;
            let due = match state.last_attempt_at {
                None => true,
                Some(last) => now.saturating_sub(last) >= interval,
            };
            if !due {
                continue;
            }
            state.last_attempt_at = Some(now);
            if let Err(err) = flush_locked(&inner.lake, &inner.streams_root, state) {
                state.last_error = Some(err.message().to_string());
            }
        }
    }
}

/// Append one batch from the head of the pending queue. The caller holds the
/// streams lock. Ordering matters for durability:
///
/// 1. append to Delta;
/// 2. checkpoint `committed_seq`/`next_seq` in `state.json`;
/// 3. rewrite the WAL without the committed events.
///
/// A crash after step 1 but before step 3 replays the batch on the next flush,
/// which is the documented at-least-once guarantee.
fn flush_locked(
    lake: &Lake,
    streams_root: &Path,
    state: &mut StreamState,
) -> Result<AppendResult, StreamError> {
    let batch_len = state.pending.len().min(state.spec.max_batch.max(1));
    if batch_len == 0 {
        return Ok(AppendResult {
            rows: 0,
            version: lake
                .version(&state.spec.database, &state.spec.table)
                .unwrap_or(state.target_version),
            files: 0,
        });
    }

    let ingest_ts = now_timestamp();
    let batch: Vec<StreamEvent> = state.pending.iter().take(batch_len).cloned().collect();
    let rows: Vec<Vec<Value>> = batch
        .iter()
        .map(|event| build_row(&state.target, &event.event, &state.spec.name, &ingest_ts))
        .collect();

    let append = lake.append(&state.spec.database, &state.spec.table, rows)?;
    let last_seq = batch
        .last()
        .map(|event| event.seq)
        .unwrap_or(state.committed_seq);

    for _ in 0..batch_len {
        state.pending.pop_front();
    }
    state.committed_seq = last_seq;
    state.committed_events += batch_len as u64;
    state.total_events = state.total_events.max(state.committed_events);
    state.last_flush_at = Some(now_ms());
    state.last_error = None;
    state.target_version = append.version;

    let dir = stream_dir(streams_root, &state.spec.name);
    write_state(&dir, state)?;
    rewrite_wal(&dir, &state.pending)?;

    Ok(append)
}

/// The event schema followed by the two metadata columns. If a user schema
/// already carries a metadata name we do not add a duplicate.
fn target_schema(event_schema: &TableSchema) -> TableSchema {
    let mut columns: Vec<ColumnDef> = event_schema.columns.clone();
    if !columns
        .iter()
        .any(|column| column.name.eq_ignore_ascii_case("_ingest_ts"))
    {
        columns.push(ColumnDef {
            name: "_ingest_ts".to_string(),
            data_type: DataType::Timestamp,
            nullable: true,
        });
    }
    if !columns
        .iter()
        .any(|column| column.name.eq_ignore_ascii_case("_stream"))
    {
        columns.push(ColumnDef {
            name: "_stream".to_string(),
            data_type: DataType::String,
            nullable: false,
        });
    }
    TableSchema::new(columns)
}

fn build_row(target: &TableSchema, event: &Value, stream: &str, ingest_ts: &str) -> Vec<Value> {
    let object = event.as_object();
    target
        .columns
        .iter()
        .map(|column| {
            if column.name.eq_ignore_ascii_case("_ingest_ts") {
                Value::String(ingest_ts.to_string())
            } else if column.name.eq_ignore_ascii_case("_stream") {
                Value::String(stream.to_string())
            } else {
                let value = object
                    .and_then(|object| lookup(object, &column.name))
                    .unwrap_or(&Value::Null);
                coerce(value, &column.data_type)
            }
        })
        .collect()
}

fn lookup<'a>(object: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    if let Some(value) = object.get(name) {
        return Some(value);
    }
    object
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value)
}

/// Coerce a JSON value to a Delta column type. Uncoercible non-null values
/// become null; nulls always stay null.
fn coerce(value: &Value, data_type: &DataType) -> Value {
    if value.is_null() {
        return Value::Null;
    }
    match data_type {
        DataType::Boolean => match value {
            Value::Bool(flag) => Value::Bool(*flag),
            Value::Number(number) => Value::Bool(number.as_f64().unwrap_or(0.0) != 0.0),
            Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" => Value::Bool(true),
                "false" | "0" | "no" => Value::Bool(false),
                _ => Value::Null,
            },
            _ => Value::Null,
        },
        DataType::Int64 => match value {
            Value::Number(number) => {
                if let Some(int) = number.as_i64() {
                    Value::Number(int.into())
                } else if let Some(float) = number.as_f64() {
                    Value::Number((float.trunc() as i64).into())
                } else {
                    Value::Null
                }
            }
            Value::String(text) => {
                let trimmed = text.trim();
                if let Ok(int) = trimmed.parse::<i64>() {
                    Value::Number(int.into())
                } else if let Ok(float) = trimmed.parse::<f64>() {
                    Value::Number((float.trunc() as i64).into())
                } else {
                    Value::Null
                }
            }
            Value::Bool(flag) => Value::Number((if *flag { 1 } else { 0 }).into()),
            _ => Value::Null,
        },
        DataType::Float64 => match value {
            Value::Number(number) => number
                .as_f64()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            Value::String(text) => text
                .trim()
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .unwrap_or(Value::Null),
            Value::Bool(flag) => {
                Value::Number(serde_json::Number::from_f64(if *flag { 1.0 } else { 0.0 }).unwrap())
            }
            _ => Value::Null,
        },
        DataType::String => match value {
            Value::String(text) => Value::String(text.clone()),
            Value::Bool(flag) => Value::String(flag.to_string()),
            Value::Number(number) => Value::String(number.to_string()),
            Value::Array(_) | Value::Object(_) => {
                Value::String(serde_json::to_string(value).unwrap_or_default())
            }
            Value::Null => Value::Null,
        },
        DataType::Date => match value {
            Value::String(text) => {
                let trimmed = text.trim();
                if NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").is_ok() {
                    Value::String(trimmed.to_string())
                } else if let Ok(datetime) = DateTime::parse_from_rfc3339(trimmed) {
                    Value::String(datetime.date_naive().to_string())
                } else {
                    Value::String(trimmed.to_string())
                }
            }
            _ => Value::Null,
        },
        DataType::Timestamp => match value {
            Value::String(text) => {
                let trimmed = text.trim();
                if DateTime::parse_from_rfc3339(trimmed).is_ok() {
                    Value::String(trimmed.to_string())
                } else if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
                    Value::String(format!("{date}T00:00:00Z"))
                } else {
                    Value::String(trimmed.to_string())
                }
            }
            Value::Number(number) => number
                .as_i64()
                .and_then(DateTime::<Utc>::from_timestamp_millis)
                .map(|dt| Value::String(dt.to_rfc3339_opts(SecondsFormat::Millis, true)))
                .unwrap_or(Value::Null),
            _ => Value::Null,
        },
        DataType::Json => value.clone(),
    }
}

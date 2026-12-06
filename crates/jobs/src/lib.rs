//! Durable local job queue for GraphCraft.
//!
//! Jobs are kept in memory behind a [`Mutex`] and mirrored to
//! `<root>/jobs.json` on every mutation. Writes use a temporary file in the
//! same directory followed by a rename, so a reader never observes a partially
//! written queue.
//!
//! The store is deliberately synchronous: the Studio worker and the HTTP
//! handlers call it from their own threads, and the mutex serialises access.
//! Jobs left in [`JobStatus::Running`] by a previous process are recovered by
//! [`JobStore::open`].

use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// The number of attempts a newly enqueued job gets by default.
pub const DEFAULT_MAX_ATTEMPTS: u32 = 3;

/// Lifecycle state of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    /// Waiting for a worker to claim the job.
    Queued,
    /// Claimed by a worker and currently executing.
    Running,
    /// Completed successfully.
    Ok,
    /// Failed permanently after exhausting its attempts.
    Error,
    /// Cancelled by a user before it reached a terminal state.
    Cancelled,
}

impl JobStatus {
    /// Whether the status is final and should no longer change.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobStatus::Ok | JobStatus::Error | JobStatus::Cancelled
        )
    }
}

/// A single durable unit of work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// Unique id in the form `job-<uuid>`.
    pub id: String,
    /// Workspace that owns the job.
    pub workspace: String,
    /// Job kind, for example `pipeline_run`.
    pub kind: String,
    /// Arbitrary JSON accepted by the handler for this kind.
    pub payload: Value,
    /// Current lifecycle state.
    pub status: JobStatus,
    /// Creation time in Unix milliseconds.
    pub created_at: i64,
    /// Time the job was last claimed, in Unix milliseconds.
    pub started_at: Option<i64>,
    /// Time the job reached a terminal state, in Unix milliseconds.
    pub finished_at: Option<i64>,
    /// Number of times the job has been claimed.
    pub attempts: u32,
    /// Maximum number of claims before a failure becomes permanent.
    pub max_attempts: u32,
    /// Principal that enqueued the job.
    pub actor: String,
    /// Handler output for a successful job.
    pub result: Option<Value>,
    /// Last failure message, retained across retries.
    pub error: Option<String>,
}

/// Errors returned by fallible [`JobStore`] operations.
#[derive(Debug)]
pub enum JobError {
    /// Reading or writing the queue file failed.
    Io(std::io::Error),
    /// The queue file or a value could not be serialised.
    Json(serde_json::Error),
    /// No job exists with the requested id.
    NotFound(String),
    /// The caller supplied an invalid argument.
    Invalid(String),
}

impl JobError {
    /// A human-readable message, identical to the `Display` representation.
    pub fn message(&self) -> String {
        self.to_string()
    }

    fn not_found(id: &str) -> Self {
        JobError::NotFound(id.to_owned())
    }

    fn invalid(message: impl Into<String>) -> Self {
        JobError::Invalid(message.into())
    }
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JobError::Io(err) => write!(f, "I/O error: {err}"),
            JobError::Json(err) => write!(f, "JSON error: {err}"),
            JobError::NotFound(id) => write!(f, "job not found: {id}"),
            JobError::Invalid(message) => write!(f, "invalid: {message}"),
        }
    }
}

impl std::error::Error for JobError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            JobError::Io(err) => Some(err),
            JobError::Json(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for JobError {
    fn from(value: std::io::Error) -> Self {
        JobError::Io(value)
    }
}

impl From<serde_json::Error> for JobError {
    fn from(value: serde_json::Error) -> Self {
        JobError::Json(value)
    }
}

/// A durable job queue rooted at a directory.
///
/// Cloning the queue is intentionally unsupported: all users share one store
/// (usually in an [`std::sync::Arc`]) so the mutex can provide the
/// single-claimant guarantee.
#[derive(Debug)]
pub struct JobStore {
    /// Directory containing `jobs.json`.
    root: PathBuf,
    /// Fully resolved path to the queue file.
    path: PathBuf,
    /// In-memory queue, ordered by insertion time.
    jobs: Mutex<Vec<Job>>,
}

impl JobStore {
    /// Open (or create) a store in `root`.
    ///
    /// Parent directories are created if necessary. Any job that was
    /// `Running` when the previous process stopped is requeued with its
    /// attempt count preserved; if it has already used all attempts it
    /// becomes [`JobStatus::Error`] with an explanatory message.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, JobError> {
        let root = root.into();
        fs::create_dir_all(&root)?;
        let path = root.join("jobs.json");

        let mut jobs = read_jobs(&path)?;
        let now = now_ms();
        let mut changed = false;

        for job in &mut jobs {
            if job.max_attempts == 0 {
                job.max_attempts = DEFAULT_MAX_ATTEMPTS;
                changed = true;
            }

            // A Running job at startup means the process that owned it is
            // gone. There is no live worker, so return it to the queue.
            if job.status == JobStatus::Running {
                changed = true;
                if job.attempts >= job.max_attempts {
                    job.status = JobStatus::Error;
                    job.finished_at = Some(now);
                    job.error = Some(format!(
                        "stale running job: the process restarted and the job exhausted all {} attempts",
                        job.max_attempts
                    ));
                } else {
                    job.status = JobStatus::Queued;
                    job.started_at = None;
                    job.finished_at = None;
                }
            }
        }

        // Materialise the queue file on first open so the store always has a
        // readable snapshot, even when it contains no jobs yet.
        if changed || !path.exists() {
            write_atomic(&path, &jobs)?;
        }

        Ok(Self {
            root,
            path,
            jobs: Mutex::new(jobs),
        })
    }

    /// Directory that contains the queue file.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Path of the queue file (`<root>/jobs.json`).
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Add a job to the queue.
    ///
    /// `workspace` and `kind` are trimmed and must not be empty. An empty
    /// `actor` is recorded as `system`. The new job has [`JobStatus::Queued`],
    /// zero attempts and [`DEFAULT_MAX_ATTEMPTS`] allowed attempts.
    pub fn enqueue(
        &self,
        workspace: &str,
        kind: &str,
        payload: Value,
        actor: &str,
    ) -> Result<Job, JobError> {
        let workspace = workspace.trim();
        if workspace.is_empty() {
            return Err(JobError::invalid("workspace is required"));
        }
        let kind = kind.trim();
        if kind.is_empty() {
            return Err(JobError::invalid("job kind is required"));
        }
        let actor = actor.trim();
        let actor = if actor.is_empty() { "system" } else { actor };

        let job = Job {
            id: format!("job-{}", Uuid::new_v4()),
            workspace: workspace.to_owned(),
            kind: kind.to_owned(),
            payload,
            status: JobStatus::Queued,
            created_at: now_ms(),
            started_at: None,
            finished_at: None,
            attempts: 0,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            actor: actor.to_owned(),
            result: None,
            error: None,
        };

        self.mutate(|jobs| {
            jobs.push(job.clone());
            Ok(job.clone())
        })
    }

    /// List jobs for one workspace, or every workspace when `workspace` is
    /// `None` or blank. Results are ordered newest first by `created_at`;
    /// jobs created in the same millisecond are returned newest-inserted first.
    pub fn list(&self, workspace: Option<&str>) -> Vec<Job> {
        let filter = workspace
            .map(str::trim)
            .filter(|workspace| !workspace.is_empty());

        let jobs = self.lock();
        let mut listed: Vec<Job> = jobs
            .iter()
            .filter(|job| match filter {
                Some(workspace) => job.workspace == workspace,
                None => true,
            })
            .cloned()
            .collect();

        // Start from reverse insertion order so equal timestamps still have a
        // deterministic newest-first ordering, then sort by time.
        listed.reverse();
        listed.sort_by(|left, right| right.created_at.cmp(&left.created_at));
        listed
    }

    /// Fetch one job by id.
    pub fn get(&self, id: &str) -> Option<Job> {
        let id = id.trim();
        let jobs = self.lock();
        jobs.iter().find(|job| job.id == id).cloned()
    }

    /// Claim the oldest queued job.
    ///
    /// The job becomes [`JobStatus::Running`], `started_at` is set to now and
    /// `attempts` is incremented. Only one caller can claim a job: the mutex
    /// plus the status transition make the operation atomic. Returns `None`
    /// when no queued job exists (or the persistence write failed).
    pub fn claim_next(&self) -> Option<Job> {
        let mut jobs = self.lock();
        let index = jobs
            .iter()
            .position(|job| job.status == JobStatus::Queued)?;
        let previous = jobs[index].clone();

        {
            let job = &mut jobs[index];
            job.status = JobStatus::Running;
            job.started_at = Some(now_ms());
            job.finished_at = None;
            job.attempts = job.attempts.saturating_add(1);
        }

        if self.save(&jobs).is_err() {
            jobs[index] = previous;
            return None;
        }

        Some(jobs[index].clone())
    }

    /// Mark a job successful and store its result.
    ///
    /// Terminal jobs are returned unchanged. Returns [`JobError::NotFound`]
    /// for an unknown id.
    pub fn complete(&self, id: &str, result: Value) -> Result<Job, JobError> {
        let id = valid_id(id)?;
        self.mutate(|jobs| {
            let job = find_mut(jobs, id)?;
            if job.status.is_terminal() {
                return Ok(job.clone());
            }
            job.status = JobStatus::Ok;
            job.result = Some(result);
            job.error = None;
            job.finished_at = Some(now_ms());
            Ok(job.clone())
        })
    }

    /// Record a failed attempt.
    ///
    /// While `attempts < max_attempts` the job returns to
    /// [`JobStatus::Queued`] with the error retained, ready for another
    /// claimant. Once all attempts are used it becomes [`JobStatus::Error`]
    /// with `finished_at` set. Terminal jobs are returned unchanged.
    pub fn fail(&self, id: &str, error: &str) -> Result<Job, JobError> {
        let id = valid_id(id)?;
        let error = error.trim();
        let error = if error.is_empty() {
            "job failed"
        } else {
            error
        };

        self.mutate(|jobs| {
            let job = find_mut(jobs, id)?;
            if job.status.is_terminal() {
                return Ok(job.clone());
            }

            job.error = Some(error.to_owned());
            job.result = None;
            if job.attempts < job.max_attempts {
                job.status = JobStatus::Queued;
                job.started_at = None;
                job.finished_at = None;
            } else {
                job.status = JobStatus::Error;
                job.finished_at = Some(now_ms());
            }
            Ok(job.clone())
        })
    }

    /// Request cancellation.
    ///
    /// `Queued` and `Running` jobs become [`JobStatus::Cancelled`] with
    /// `finished_at` set; terminal jobs are returned unchanged. A worker
    /// running a cancelled job observes the new status through [`Self::get`].
    pub fn cancel(&self, id: &str) -> Result<Job, JobError> {
        let id = valid_id(id)?;
        self.mutate(|jobs| {
            let job = find_mut(jobs, id)?;
            if job.status.is_terminal() {
                return Ok(job.clone());
            }
            job.status = JobStatus::Cancelled;
            job.finished_at = Some(now_ms());
            Ok(job.clone())
        })
    }

    /// Apply `action` and persist the queue, rolling back the in-memory state
    /// if either the action or the write fails.
    fn mutate<T>(
        &self,
        action: impl FnOnce(&mut Vec<Job>) -> Result<T, JobError>,
    ) -> Result<T, JobError> {
        let mut jobs = self.lock();
        let backup = jobs.clone();

        let value = match action(&mut jobs) {
            Ok(value) => value,
            Err(err) => {
                *jobs = backup;
                return Err(err);
            }
        };

        if let Err(err) = self.save(&jobs) {
            *jobs = backup;
            return Err(err);
        }

        Ok(value)
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Job>> {
        // A panic in one caller must not make the queue permanently unusable.
        self.jobs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, jobs: &[Job]) -> Result<(), JobError> {
        write_atomic(&self.path, jobs)
    }
}

fn valid_id(id: &str) -> Result<&str, JobError> {
    let id = id.trim();
    if id.is_empty() {
        Err(JobError::invalid("job id is required"))
    } else {
        Ok(id)
    }
}

fn find_mut<'a>(jobs: &'a mut [Job], id: &str) -> Result<&'a mut Job, JobError> {
    jobs.iter_mut()
        .find(|job| job.id == id)
        .ok_or_else(|| JobError::not_found(id))
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Read `jobs.json`, accepting the canonical array form as well as a legacy
/// `{ "jobs": [...] }` wrapper.
fn read_jobs(path: &Path) -> Result<Vec<Job>, JobError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };

    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Err(JobError::invalid("jobs.json is empty"));
    }

    let value: Value = serde_json::from_slice(&bytes)?;
    match value {
        Value::Array(_) => Ok(serde_json::from_value(value)?),
        Value::Object(mut object) => match object.remove("jobs") {
            Some(jobs) => Ok(serde_json::from_value(jobs)?),
            None => Err(JobError::invalid("jobs.json object is missing `jobs`")),
        },
        _ => Err(JobError::invalid("jobs.json must contain an array of jobs")),
    }
}

/// Write `jobs` to `path` through a temporary sibling file and an atomic
/// rename. The temporary file is removed if any step fails.
fn write_atomic(path: &Path, jobs: &[Job]) -> Result<(), JobError> {
    let parent = path
        .parent()
        .ok_or_else(|| JobError::invalid("jobs.json has no parent directory"))?;
    fs::create_dir_all(parent)?;

    let data = serde_json::to_vec_pretty(jobs)?;
    let temporary = parent.join(format!(".jobs-{}.tmp", Uuid::new_v4()));

    let written = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(&data)?;
        file.flush()?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();

    if let Err(err) = written {
        let _ = fs::remove_file(&temporary);
        return Err(err.into());
    }

    Ok(())
}

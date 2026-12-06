//! Public-API tests for the durable job store.

use std::fs;
use std::sync::{Arc, Barrier};
use std::thread;

use graphcraft_jobs::{DEFAULT_MAX_ATTEMPTS, Job, JobError, JobStatus, JobStore};
use serde_json::json;
use tempfile::TempDir;

fn temp_store() -> (TempDir, JobStore) {
    let dir = TempDir::new().expect("temp dir");
    let store = JobStore::open(dir.path()).expect("open store");
    (dir, store)
}

fn read_jobs_file(dir: &TempDir) -> Vec<Job> {
    let text = fs::read_to_string(dir.path().join("jobs.json")).expect("read jobs.json");
    serde_json::from_str(&text).expect("parse jobs.json")
}

#[test]
fn enqueue_get_and_list_filter() {
    let (_dir, store) = temp_store();

    let first = store
        .enqueue("ws-a", "pipeline_run", json!({"n": 1}), "alice")
        .expect("enqueue first");
    let second = store
        .enqueue("ws-a", "report", json!({"n": 2}), "bob")
        .expect("enqueue second");
    let third = store
        .enqueue("ws-b", "stream_flush", json!({"n": 3}), "")
        .expect("enqueue third");

    assert!(first.id.starts_with("job-"));
    assert_ne!(first.id, second.id);
    assert_eq!(first.workspace, "ws-a");
    assert_eq!(first.kind, "pipeline_run");
    assert_eq!(first.payload, json!({"n": 1}));
    assert_eq!(first.status, JobStatus::Queued);
    assert_eq!(first.attempts, 0);
    assert_eq!(first.max_attempts, DEFAULT_MAX_ATTEMPTS);
    assert_eq!(first.actor, "alice");
    assert!(first.created_at > 1_700_000_000_000);
    assert!(first.started_at.is_none());
    assert!(first.finished_at.is_none());
    assert!(first.result.is_none());
    assert!(first.error.is_none());
    assert_eq!(third.actor, "system");

    let all = store.list(None);
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].id, third.id);
    assert_eq!(all[1].id, second.id);
    assert_eq!(all[2].id, first.id);

    let ws_a = store.list(Some("ws-a"));
    assert_eq!(ws_a.len(), 2);
    assert_eq!(ws_a[0].id, second.id);
    assert_eq!(ws_a[1].id, first.id);
    assert_eq!(store.list(Some("ws-b")).len(), 1);
    assert_eq!(store.list(Some("  ")).len(), 3);
    assert!(store.list(Some("missing")).is_empty());

    assert_eq!(store.get(&first.id), Some(first));
    assert!(store.get("job-missing").is_none());
    assert!(store.enqueue("", "kind", json!(null), "a").is_err());
    assert!(store.enqueue("ws", "", json!(null), "a").is_err());
}

#[test]
fn claim_is_fifo_and_sets_running() {
    let (_dir, store) = temp_store();
    let first = store.enqueue("ws", "a", json!({}), "tester").unwrap();
    let second = store.enqueue("ws", "b", json!({}), "tester").unwrap();
    let third = store.enqueue("ws", "c", json!({}), "tester").unwrap();

    let claimed_first = store.claim_next().expect("claim first");
    assert_eq!(claimed_first.id, first.id);
    assert_eq!(claimed_first.status, JobStatus::Running);
    assert_eq!(claimed_first.attempts, 1);
    assert!(claimed_first.started_at.is_some());
    assert!(claimed_first.finished_at.is_none());

    assert_eq!(store.claim_next().unwrap().id, second.id);
    assert_eq!(store.claim_next().unwrap().id, third.id);
    assert!(store.claim_next().is_none());
}

#[test]
fn only_one_thread_can_claim_a_job() {
    let dir = TempDir::new().expect("temp dir");
    let store = Arc::new(JobStore::open(dir.path()).expect("open store"));
    let queued = store
        .enqueue("ws", "a", json!({}), "tester")
        .expect("enqueue");

    let workers = 8;
    let barrier = Arc::new(Barrier::new(workers));
    let handles: Vec<_> = (0..workers)
        .map(|_| {
            let store = Arc::clone(&store);
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                store.claim_next()
            })
        })
        .collect();

    let mut claimed = Vec::new();
    for handle in handles {
        if let Some(job) = handle.join().expect("worker") {
            claimed.push(job);
        }
    }

    assert_eq!(claimed.len(), 1, "exactly one worker must win the claim");
    assert_eq!(claimed[0].id, queued.id);
    assert_eq!(claimed[0].status, JobStatus::Running);
    assert_eq!(claimed[0].attempts, 1);
    assert!(store.claim_next().is_none());

    let persisted = read_jobs_file(&dir);
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].status, JobStatus::Running);
    assert_eq!(persisted[0].attempts, 1);
}

#[test]
fn complete_records_result_and_finish_time() {
    let (_dir, store) = temp_store();
    let job = store.enqueue("ws", "a", json!({}), "tester").unwrap();
    let claimed = store.claim_next().unwrap();
    assert_eq!(claimed.id, job.id);

    let done = store.complete(&job.id, json!({"rows": 42})).unwrap();
    assert_eq!(done.status, JobStatus::Ok);
    assert_eq!(done.result, Some(json!({"rows": 42})));
    assert_eq!(done.attempts, 1);
    assert!(done.started_at.is_some());
    assert!(done.finished_at.is_some());
    assert!(done.error.is_none());
    assert_eq!(store.get(&job.id), Some(done));

    // Idempotent for a terminal job.
    let again = store.complete(&job.id, json!({"rows": 0})).unwrap();
    assert_eq!(again.result, Some(json!({"rows": 42})));
    assert!(store.claim_next().is_none());
}

#[test]
fn failure_retries_then_becomes_terminal() {
    let (_dir, store) = temp_store();
    let job = store.enqueue("ws", "a", json!({}), "tester").unwrap();

    for attempt in 1..=DEFAULT_MAX_ATTEMPTS {
        let claimed = store.claim_next().expect("claim for attempt");
        assert_eq!(claimed.id, job.id);
        assert_eq!(claimed.attempts, attempt);
        assert_eq!(claimed.status, JobStatus::Running);

        let failed = store.fail(&job.id, "boom").unwrap();
        assert_eq!(failed.error.as_deref(), Some("boom"));

        if attempt < DEFAULT_MAX_ATTEMPTS {
            assert_eq!(failed.status, JobStatus::Queued);
            assert!(failed.started_at.is_none());
            assert!(failed.finished_at.is_none());
        } else {
            assert_eq!(failed.status, JobStatus::Error);
            assert!(failed.finished_at.is_some());
        }
    }

    assert!(store.claim_next().is_none());
    let final_job = store.get(&job.id).unwrap();
    assert_eq!(final_job.status, JobStatus::Error);
    assert_eq!(final_job.attempts, DEFAULT_MAX_ATTEMPTS);
    assert_eq!(final_job.error.as_deref(), Some("boom"));

    // A terminal error is not resurrected.
    let unchanged = store.fail(&job.id, "again").unwrap();
    assert_eq!(unchanged.status, JobStatus::Error);
    assert_eq!(unchanged.error.as_deref(), Some("boom"));
}

#[test]
fn cancel_queued_job() {
    let (_dir, store) = temp_store();
    let job = store.enqueue("ws", "a", json!({}), "tester").unwrap();

    let cancelled = store.cancel(&job.id).unwrap();
    assert_eq!(cancelled.status, JobStatus::Cancelled);
    assert!(cancelled.finished_at.is_some());
    assert!(cancelled.started_at.is_none());
    assert!(store.claim_next().is_none());

    // Cancelling again leaves the terminal job untouched.
    let again = store.cancel(&job.id).unwrap();
    assert_eq!(again, cancelled);

    // Completing a cancelled job must not revive it.
    let completed = store.complete(&job.id, json!({"ok": true})).unwrap();
    assert_eq!(completed.status, JobStatus::Cancelled);
    assert!(completed.result.is_none());
}

#[test]
fn cancel_running_job_is_visible_to_worker() {
    let (_dir, store) = temp_store();
    let job = store.enqueue("ws", "a", json!({}), "tester").unwrap();
    let claimed = store.claim_next().unwrap();
    assert_eq!(claimed.status, JobStatus::Running);

    let cancelled = store.cancel(&job.id).unwrap();
    assert_eq!(cancelled.status, JobStatus::Cancelled);
    assert_eq!(cancelled.started_at, claimed.started_at);
    assert!(cancelled.finished_at.is_some());
    assert_eq!(cancelled.attempts, 1);

    // The worker polls get() and sees the cancellation.
    let observed = store.get(&job.id).unwrap();
    assert_eq!(observed.status, JobStatus::Cancelled);
    assert!(store.claim_next().is_none());
}

#[test]
fn reopen_preserves_jobs() {
    let dir = TempDir::new().expect("temp dir");
    let store = JobStore::open(dir.path()).expect("open store");

    let completed = store
        .enqueue("ws", "done", json!({"n": 1}), "tester")
        .unwrap();
    let claimed = store.claim_next().unwrap();
    assert_eq!(claimed.id, completed.id);
    store.complete(&completed.id, json!({"rows": 7})).unwrap();

    let queued = store
        .enqueue("ws", "queued", json!({"n": 2}), "tester")
        .unwrap();
    let claimed = store.claim_next().unwrap();
    assert_eq!(claimed.id, queued.id);
    store.fail(&queued.id, "not now").unwrap();
    drop(store);

    let reopened = JobStore::open(dir.path()).expect("reopen store");
    let jobs = reopened.list(None);
    assert_eq!(jobs.len(), 2);

    let completed_after = reopened.get(&completed.id).unwrap();
    assert_eq!(completed_after.status, JobStatus::Ok);
    assert_eq!(completed_after.result, Some(json!({"rows": 7})));

    let queued_after = reopened.get(&queued.id).unwrap();
    assert_eq!(queued_after.status, JobStatus::Queued);
    assert_eq!(queued_after.attempts, 1);
    assert_eq!(queued_after.error.as_deref(), Some("not now"));

    let third = reopened
        .enqueue("ws", "later", json!({}), "tester")
        .unwrap();
    assert_eq!(reopened.list(None).len(), 3);
    assert_eq!(reopened.list(None)[0].id, third.id);
}

#[test]
fn stale_running_job_is_requeued_with_attempts_preserved() {
    let dir = TempDir::new().expect("temp dir");
    let store = JobStore::open(dir.path()).expect("open store");
    let job = store.enqueue("ws", "a", json!({}), "tester").unwrap();

    let claimed = store.claim_next().unwrap();
    assert_eq!(claimed.attempts, 1);
    drop(store);

    let reopened = JobStore::open(dir.path()).expect("reopen store");
    let recovered = reopened.get(&job.id).unwrap();
    assert_eq!(recovered.status, JobStatus::Queued);
    assert_eq!(recovered.attempts, 1);
    assert!(recovered.started_at.is_none());
    assert!(recovered.finished_at.is_none());

    let reclaimed = reopened.claim_next().unwrap();
    assert_eq!(reclaimed.id, job.id);
    assert_eq!(reclaimed.attempts, 2);
}

#[test]
fn stale_running_job_that_exhausted_attempts_becomes_error() {
    let dir = TempDir::new().expect("temp dir");
    let store = JobStore::open(dir.path()).expect("open store");
    let job = store.enqueue("ws", "a", json!({}), "tester").unwrap();

    // Two failed attempts, then a third claim that is never completed.
    store.claim_next().unwrap();
    store.fail(&job.id, "first").unwrap();
    store.claim_next().unwrap();
    store.fail(&job.id, "second").unwrap();
    let running = store.claim_next().unwrap();
    assert_eq!(running.attempts, DEFAULT_MAX_ATTEMPTS);
    assert_eq!(running.status, JobStatus::Running);
    drop(store);

    let reopened = JobStore::open(dir.path()).expect("reopen store");
    let recovered = reopened.get(&job.id).unwrap();
    assert_eq!(recovered.status, JobStatus::Error);
    assert_eq!(recovered.attempts, DEFAULT_MAX_ATTEMPTS);
    assert!(recovered.finished_at.is_some());
    let message = recovered.error.expect("explanatory error");
    assert!(message.contains("stale"), "message was: {message}");
    assert!(message.contains("exhausted"), "message was: {message}");
    assert!(reopened.claim_next().is_none());
}

#[test]
fn jobs_file_is_valid_json_and_has_no_temp_leftovers() {
    let (dir, store) = temp_store();
    let first = store.enqueue("ws", "a", json!({"n": 1}), "tester").unwrap();
    let second = store.enqueue("ws", "b", json!({"n": 2}), "tester").unwrap();

    let claimed = store.claim_next().unwrap();
    assert_eq!(claimed.id, first.id);
    store.complete(&first.id, json!({"rows": 1})).unwrap();

    let path = dir.path().join("jobs.json");
    assert_eq!(store.path(), path);
    assert_eq!(store.root(), dir.path());

    let text = fs::read_to_string(&path).unwrap();
    assert!(text.trim_start().starts_with('['));
    let jobs: Vec<Job> = serde_json::from_str(&text).unwrap();
    assert_eq!(jobs.len(), 2);
    assert_eq!(
        jobs.iter().find(|job| job.id == first.id).unwrap().status,
        JobStatus::Ok
    );
    assert_eq!(
        jobs.iter().find(|job| job.id == second.id).unwrap().status,
        JobStatus::Queued
    );

    for entry in fs::read_dir(dir.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.contains(".tmp"), "temporary file left behind: {name}");
    }
}

#[test]
fn empty_store_is_usable_and_creates_directories() {
    let dir = TempDir::new().expect("temp dir");
    let root = dir.path().join("nested").join("jobs");
    let store = JobStore::open(&root).expect("open nested store");

    assert!(root.is_dir());
    let path = root.join("jobs.json");
    assert!(path.is_file());
    let text = fs::read_to_string(&path).unwrap();
    let persisted: Vec<Job> = serde_json::from_str(&text).unwrap();
    assert!(persisted.is_empty());
    assert!(store.list(None).is_empty());
    assert!(store.list(Some("ws")).is_empty());
    assert!(store.get("job-missing").is_none());
    assert!(store.claim_next().is_none());
    drop(store);

    let reopened = JobStore::open(&root).expect("reopen empty store");
    assert!(reopened.list(None).is_empty());
}

#[test]
fn statuses_serialize_lowercase() {
    let cases = [
        (JobStatus::Queued, "queued"),
        (JobStatus::Running, "running"),
        (JobStatus::Ok, "ok"),
        (JobStatus::Error, "error"),
        (JobStatus::Cancelled, "cancelled"),
    ];

    for (status, expected) in cases {
        let encoded = serde_json::to_string(&status).unwrap();
        assert_eq!(encoded, format!("\"{expected}\""));
        let decoded: JobStatus = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, status);
    }

    let (_dir, store) = temp_store();
    let job = store.enqueue("ws", "a", json!({}), "tester").unwrap();
    let encoded = serde_json::to_value(job).unwrap();
    assert_eq!(encoded["status"], json!("queued"));
}

#[test]
fn unknown_ids_are_not_found_errors() {
    let (_dir, store) = temp_store();

    let complete = store.complete("job-nope", json!({})).unwrap_err();
    let fail = store.fail("job-nope", "boom").unwrap_err();
    let cancel = store.cancel("job-nope").unwrap_err();

    for error in [complete, fail, cancel] {
        assert!(matches!(error, JobError::NotFound(_)));
        assert!(error.to_string().contains("not found"));
    }

    let error = store.cancel("job-abc").unwrap_err();
    assert!(matches!(error, JobError::NotFound(ref id) if id == "job-abc"));
}

//! Background job worker. One process, one worker; the queue is durable.

use super::Platform;
use super::audit;
use graphcraft_jobs::JobStatus;
use std::sync::Arc;
use std::time::Duration;

pub fn start(platform: Arc<Platform>) {
    let _ = std::thread::Builder::new()
        .name("graphcraft-jobs".into())
        .spawn(move || {
            loop {
                let Some(job) = platform.jobs.claim_next() else {
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                };
                let result = match job.kind.as_str() {
                    "pipeline_run" => run_pipeline(&platform, &job),
                    other => Err(format!("unsupported job kind {other:?}")),
                };
                let cancelled = platform
                    .jobs
                    .get(&job.id)
                    .map(|j| j.status == JobStatus::Cancelled)
                    .unwrap_or(false);
                if cancelled {
                    audit::log(
                        &platform.audit,
                        &job.workspace,
                        &job.actor,
                        "",
                        "JOB",
                        &format!("/jobs/{}", job.id),
                        200,
                        "job.cancelled",
                    );
                    continue;
                }
                match result {
                    Ok(value) => {
                        let _ = platform.jobs.complete(&job.id, value.clone());
                        audit::log(
                            &platform.audit,
                            &job.workspace,
                            &job.actor,
                            "",
                            "JOB",
                            &format!("/jobs/{}", job.id),
                            200,
                            "job.pipeline_run.ok",
                        );
                    }
                    Err(error) => {
                        let _ = platform.jobs.fail(&job.id, &error);
                        audit::log(
                            &platform.audit,
                            &job.workspace,
                            &job.actor,
                            "",
                            "JOB",
                            &format!("/jobs/{}", job.id),
                            500,
                            "job.pipeline_run.error",
                        );
                    }
                }
            }
        });
}

fn run_pipeline(
    platform: &Arc<Platform>,
    job: &graphcraft_jobs::Job,
) -> Result<serde_json::Value, String> {
    let pipeline_id = job
        .payload
        .get("pipeline_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "pipeline_run payload needs pipeline_id".to_string())?;
    let studio = platform.studio(&job.workspace)?;
    let pipeline = studio
        .pipelines
        .get(pipeline_id)
        .map_err(|e| e.to_string())?;
    let run = graphcraft_pipelines::run(&studio.lake, &pipeline);
    let _ = studio.pipelines.record_run(pipeline_id, &run);
    let value = run.to_json();
    if run.status == "ok" {
        Ok(value)
    } else {
        Err(run
            .message
            .clone()
            .unwrap_or_else(|| format!("pipeline run finished with status {}", run.status)))
    }
}

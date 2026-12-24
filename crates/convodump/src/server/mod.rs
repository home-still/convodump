//! The transcription HTTP server.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::DefaultBodyLimit;
use axum::routing::{get, post};
use axum::Router;
use convodump_core::config::ConvodumpConfig;
use convodump_core::models::EngineInfo;
use tokio::sync::Semaphore;

pub mod auth;
pub mod routes;

const BYTES_PER_MB: u64 = 1024 * 1024;
/// How the folder of a job in `work_dir` begins. It holds the sound and every word heard in it.
const JOB_PREFIX: &str = "job-";

/// Deletes what a server that was killed in the middle of a job left in `work_dir`, and says how many
/// folders that were. A job deletes its own when it ends; one that is killed cannot. For a server that
/// has its address already: before that another one may be running on the same `work_dir`.
pub fn clear_left_jobs(work_dir: &Path) -> std::io::Result<usize> {
    let mut left = 0;
    for entry in std::fs::read_dir(work_dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && entry.file_name().to_string_lossy().starts_with(JOB_PREFIX)
        {
            std::fs::remove_dir_all(entry.path())?;
            left += 1;
        }
    }
    Ok(left)
}

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<ConvodumpConfig>,
    /// Reported by `/v1/health`; `language_requested` carries the configured language.
    pub engine: Arc<EngineInfo>,
    pub work_dir: PathBuf,
    /// One permit: one job at a time.
    pub semaphore: Arc<Semaphore>,
}

impl AppState {
    pub fn new(cfg: ConvodumpConfig, engine: EngineInfo, work_dir: PathBuf) -> Self {
        Self {
            cfg: Arc::new(cfg),
            engine: Arc::new(engine),
            work_dir,
            semaphore: Arc::new(Semaphore::new(1)),
        }
    }

    pub fn busy(&self) -> bool {
        self.semaphore.available_permits() == 0
    }
}

pub fn router(state: AppState) -> Router {
    let limit = state.cfg.server.max_upload_mb.saturating_mul(BYTES_PER_MB) as usize;
    Router::new()
        .route("/v1/health", get(routes::health))
        .route(
            "/v1/media",
            post(routes::post_media).layer(DefaultBodyLimit::max(limit)),
        )
        .with_state(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_killed_servers_jobs_go_and_nothing_else() {
        let work = tempfile::tempdir().unwrap();
        for (name, file) in [
            ("job-a1b2c3", "runs/0001.json"),
            ("job-d4e5f6", "input"),
            ("notes", "mine.txt"),
        ] {
            let path = work.path().join(name).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "words").unwrap();
        }
        std::fs::write(work.path().join("job-list.txt"), "a file").unwrap();

        assert_eq!(clear_left_jobs(work.path()).unwrap(), 2);
        assert_eq!(clear_left_jobs(work.path()).unwrap(), 0);
        let mut kept: Vec<_> = std::fs::read_dir(work.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        kept.sort();
        assert_eq!(kept, ["job-list.txt", "notes"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_is_called_a_job_leads_nowhere() {
        let work = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("kept"), "words").unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), work.path().join("job-link")).unwrap();

        assert_eq!(clear_left_jobs(work.path()).unwrap(), 0);
        assert!(elsewhere.path().join("kept").exists());
    }
}

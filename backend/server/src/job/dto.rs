use serde::Serialize;
use serde_json::Value;

use super::{
    download_chapter::DownloadChapterJob,
    download_chapters::DownloadChaptersJob,
    refresh_library::RefreshLibraryJob,
    state::{Job, JobState, RunningJob},
};

#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", tag = "type", content = "data")]
pub enum JobDetail {
    Pending(Value),
    Completed(Value),
    Error(Value),
}

impl JobDetail {
    pub async fn from_job(job: &RunningJob) -> Self {
        match job {
            RunningJob::Chapter(job) => Self::from_download_chapter_job(job).await,
            RunningJob::UnreadChapters(job) | RunningJob::ScanlatorChapters(job) => {
                Self::from_download_chapters_job(job).await
            }
            RunningJob::LibraryChapters(job) | RunningJob::LibraryDetails(job) => {
                Self::from_refresh_library_job(job).await
            }
        }
    }

    async fn from_download_chapter_job(job: &DownloadChapterJob) -> Self {
        match job.poll().await {
            JobState::InProgress(v) => JobDetail::Pending(serde_json::to_value(v).unwrap()),
            JobState::Completed(v) => JobDetail::Completed(serde_json::to_value(v).unwrap()),
            JobState::Errored(v) => JobDetail::Error(serde_json::to_value(v).unwrap()),
        }
    }

    async fn from_download_chapters_job(job: &DownloadChaptersJob) -> Self {
        match job.poll().await {
            JobState::InProgress(v) => JobDetail::Pending(serde_json::to_value(v).unwrap()),
            JobState::Completed(_) => JobDetail::Completed(().into()),
            JobState::Errored(v) => JobDetail::Error(serde_json::to_value(v).unwrap()),
        }
    }

    async fn from_refresh_library_job(job: &RefreshLibraryJob) -> Self {
        match job.poll().await {
            JobState::InProgress(v) => JobDetail::Pending(serde_json::to_value(v).unwrap()),
            JobState::Completed(_) => JobDetail::Completed(().into()),
            JobState::Errored(v) => JobDetail::Error(serde_json::to_value(v).unwrap()),
        }
    }
}

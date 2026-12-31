use std::sync::Arc;

use futures::{lock::Mutex, pin_mut, StreamExt};
use serde::Serialize;
use shared::{
    chapter_storage::ChapterStorage,
    database::Database,
    model::MangaId,
    settings::ChapterTitleFormat,
    source::Source,
    usecases::{
        self,
        fetch_manga_chapters_in_batch::{Filter as ChapterToDownloadFilter, ProgressReport},
    },
};
use tokio_util::sync::CancellationToken;

use crate::ErrorResponse;

use super::state::{Job, JobState};

#[derive(Default)]
enum Status {
    #[default]
    Initializing,
    Initialized(ProgressReport),
}

#[derive(Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE", tag = "type")]
pub enum Progress {
    Initializing,
    Downloading { downloaded: usize, total: usize },
}

pub struct DownloadChaptersJob {
    cancellation_token: CancellationToken,
    status: Arc<Mutex<Status>>,
}

impl DownloadChaptersJob {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_new(
        source: Source,
        database: Arc<Database>,
        chapter_storage: ChapterStorage,
        manga_id: MangaId,
        filter: ChapterToDownloadFilter,
        langs: Vec<String>,
        concurrent_requests_pages: usize,
        optimize_image: bool,
        chapter_title_format: ChapterTitleFormat,
    ) -> Self {
        let cancellation_token = CancellationToken::new();
        let cancellation_token_clone = cancellation_token.clone();

        let status: Arc<Mutex<Status>> = Default::default();
        let status_clone = status.clone();

        tokio::spawn(async move {
            let status = status_clone;
            let cancellation_token = cancellation_token_clone;
            let db_clone = database.clone();
            let lang_refs: Vec<&str> = langs.iter().map(|s| s.as_str()).collect();

            let progress_report_stream = usecases::fetch_manga_chapters_in_batch(
                cancellation_token.clone(),
                &source,
                &db_clone,
                &chapter_storage,
                manga_id,
                filter,
                &lang_refs,
                concurrent_requests_pages,
                optimize_image,
                chapter_title_format,
            );

            pin_mut!(progress_report_stream);

            while let Some(progress_report) = progress_report_stream.next().await {
                let terminated = matches!(
                    &progress_report,
                    ProgressReport::Finished
                        | ProgressReport::Errored(_)
                        | ProgressReport::Cancelled
                );

                *status.lock().await = Status::Initialized(progress_report);

                if terminated {
                    break;
                }
            }
        });

        Self {
            cancellation_token,
            status,
        }
    }
}

impl Job for DownloadChaptersJob {
    type Progress = Progress;
    type Output = ();
    type Error = ErrorResponse;

    async fn cancel(&self) -> Result<(), crate::AppError> {
        self.cancellation_token.cancel();

        Ok(())
    }

    async fn poll(&self) -> JobState<Self::Progress, Self::Output, Self::Error> {
        let status = &*self.status.lock().await;

        match status {
            Status::Initializing => JobState::InProgress(Progress::Initializing),
            Status::Initialized(report) => match report {
                ProgressReport::Progressing { downloaded, total } => {
                    JobState::InProgress(Progress::Downloading {
                        downloaded: *downloaded,
                        total: *total,
                    })
                }
                ProgressReport::Finished => JobState::Completed(()),
                ProgressReport::Errored(e) => JobState::Errored(crate::ErrorResponse {
                    message: e.to_string(),
                }),
                ProgressReport::Cancelled => JobState::Completed(()),
            },
        }
    }
}

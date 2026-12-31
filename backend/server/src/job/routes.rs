use crate::{job::State, AppError};
use anyhow::anyhow;
use axum::{
    extract::{Path, State as StateExtractor},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use shared::{
    model::{ChapterId, MangaId},
    source_collection::SourceCollection,
    usecases::fetch_manga_chapters_in_batch::Filter as ChaptersToDownloadFilter,
};
use uuid::Uuid;

use crate::job::dto::JobDetail;
use crate::job::state::RunningJob;
use crate::state::State as AppState;

use super::{
    download_chapter::DownloadChapterJob,
    download_chapters::DownloadChaptersJob,
    refresh_library::{RefreshLibraryJob, RefreshTarget},
    state::Job,
};

pub fn routes() -> Router<AppState> {
    Router::<AppState>::new()
        .route("/jobs/download-chapter", post(create_download_chapter_job))
        .route(
            "/jobs/download-unread-chapters",
            post(create_download_unread_chapters_job),
        )
        .route(
            "/jobs/download-specific-chapters",
            post(create_download_specific_chapters_job),
        )
        .route(
            "/jobs/download-scanlator-chapters",
            post(create_download_scanlator_chapters_job),
        )
        .route(
            "/jobs/refresh-library-chapters",
            post(create_refresh_library_chapters_job),
        )
        .route(
            "/jobs/refresh-library-details",
            post(create_refresh_library_details_job),
        )
        .route("/jobs/{id}", get(get_job).delete(cancel_job))
}

#[derive(Deserialize)]
struct CreateDownloadChapterJobBody {
    source_id: String,
    manga_id: String,
    chapter_id: String,
    current_chapter_id: Option<String>,
}

impl From<CreateDownloadChapterJobBody> for ChapterId {
    fn from(value: CreateDownloadChapterJobBody) -> Self {
        ChapterId::from_strings(value.source_id, value.manga_id, value.chapter_id)
    }
}

async fn create_download_chapter_job(
    StateExtractor(AppState {
        database,
        settings,
        source_manager,
        chapter_storage,
        download_semaphore,
        ..
    }): StateExtractor<AppState>,
    StateExtractor(State { job_registry }): StateExtractor<State>,
    Json(body): Json<CreateDownloadChapterJobBody>,
) -> Result<Json<Uuid>, AppError> {
    let id = Uuid::new_v4();
    let chapter_storage = chapter_storage.lock().await.clone();
    let settings = settings.lock().await.clone();
    let current_chapter_id = if let Some(v) = body.current_chapter_id.clone() {
        Some(ChapterId::from_strings(
            body.source_id.clone(),
            body.manga_id.clone(),
            v,
        ))
    } else {
        None
    };
    let job = DownloadChapterJob::spawn_new(
        source_manager,
        database,
        chapter_storage,
        body.into(),
        settings.concurrent_requests_pages.unwrap_or(4),
        settings.optimize_image,
        download_semaphore,
        settings.ram_storage_enabled,
        current_chapter_id,
        settings.chapter_title_format,
    );

    job_registry
        .lock()
        .await
        .insert(id, RunningJob::Chapter(job));

    Ok(Json(id))
}

#[derive(Deserialize)]
struct CreateDownloadUnreadChaptersJobBody {
    source_id: String,
    manga_id: String,
    amount: Option<usize>,
    langs: Option<Vec<String>>,
}

impl From<CreateDownloadUnreadChaptersJobBody> for MangaId {
    fn from(value: CreateDownloadUnreadChaptersJobBody) -> Self {
        MangaId::from_strings(value.source_id, value.manga_id)
    }
}

#[allow(clippy::too_many_arguments)]
async fn spawn_download_chapters_job(
    source_manager: std::sync::Arc<tokio::sync::Mutex<shared::source_manager::SourceManager>>,
    database: std::sync::Arc<shared::database::Database>,
    chapter_storage: std::sync::Arc<tokio::sync::Mutex<shared::chapter_storage::ChapterStorage>>,
    settings: std::sync::Arc<tokio::sync::Mutex<shared::settings::Settings>>,
    job_registry: std::sync::Arc<futures::lock::Mutex<std::collections::HashMap<Uuid, RunningJob>>>,
    manga_id: MangaId,
    filter: ChaptersToDownloadFilter,
    langs: Vec<String>,
    running_job: impl FnOnce(DownloadChaptersJob) -> RunningJob,
) -> Result<Json<Uuid>, AppError> {
    let chapter_storage = chapter_storage.lock().await.clone();
    let source = {
        let sm = source_manager.lock().await;
        sm.get_by_id(manga_id.source_id())
            .ok_or(AppError::SourceNotFound)?
            .clone()
    };
    let settings = settings.lock().await.clone();

    let id = Uuid::new_v4();
    let job = DownloadChaptersJob::spawn_new(
        source,
        database,
        chapter_storage,
        manga_id,
        filter,
        langs,
        settings.concurrent_requests_pages.unwrap_or(4),
        settings.optimize_image,
        settings.chapter_title_format,
    );

    job_registry.lock().await.insert(id, running_job(job));

    Ok(Json(id))
}

async fn create_download_unread_chapters_job(
    StateExtractor(AppState {
        source_manager,
        database,
        chapter_storage,
        settings,
        ..
    }): StateExtractor<AppState>,
    StateExtractor(State { job_registry }): StateExtractor<State>,
    Json(body): Json<CreateDownloadUnreadChaptersJobBody>,
) -> Result<Json<Uuid>, AppError> {
    let langs = body.langs.clone().unwrap_or_default();

    let filter = match body.amount {
        Some(amount) => ChaptersToDownloadFilter::NextUnreadChapters(amount),
        None => ChaptersToDownloadFilter::AllUnreadChapters,
    };
    let manga_id = MangaId::from(body);

    spawn_download_chapters_job(
        source_manager,
        database,
        chapter_storage,
        settings,
        job_registry,
        manga_id,
        filter,
        langs,
        RunningJob::UnreadChapters,
    )
    .await
}

#[derive(Deserialize)]
struct CreateDownloadSpecificChaptersJobBody {
    source_id: String,
    manga_id: String,
    chapter_ranges: String,
    langs: Option<Vec<String>>,
}

impl From<CreateDownloadSpecificChaptersJobBody> for MangaId {
    fn from(value: CreateDownloadSpecificChaptersJobBody) -> Self {
        MangaId::from_strings(value.source_id, value.manga_id)
    }
}

async fn create_download_specific_chapters_job(
    StateExtractor(AppState {
        source_manager,
        database,
        chapter_storage,
        settings,
        ..
    }): StateExtractor<AppState>,
    StateExtractor(State { job_registry }): StateExtractor<State>,
    Json(body): Json<CreateDownloadSpecificChaptersJobBody>,
) -> Result<Json<Uuid>, AppError> {
    if body.chapter_ranges.trim().is_empty() {
        return Err(AppError::Other(anyhow::anyhow!(
            "chapter_ranges must not be empty"
        )));
    }

    let langs = body.langs.clone().unwrap_or_default();
    let filter = ChaptersToDownloadFilter::SpecificChapters(body.chapter_ranges.clone());
    let manga_id = MangaId::from(body);

    spawn_download_chapters_job(
        source_manager,
        database,
        chapter_storage,
        settings,
        job_registry,
        manga_id,
        filter,
        langs,
        RunningJob::UnreadChapters,
    )
    .await
}

#[derive(Deserialize)]
struct CreateDownloadScanlatorChaptersJobBody {
    source_id: String,
    manga_id: String,
    scanlator: String,
    amount: Option<usize>,
    langs: Option<Vec<String>>,
}

impl From<CreateDownloadScanlatorChaptersJobBody> for MangaId {
    fn from(value: CreateDownloadScanlatorChaptersJobBody) -> Self {
        MangaId::from_strings(value.source_id, value.manga_id)
    }
}

async fn create_download_scanlator_chapters_job(
    StateExtractor(AppState {
        source_manager,
        database,
        chapter_storage,
        settings,
        ..
    }): StateExtractor<AppState>,
    StateExtractor(State { job_registry }): StateExtractor<State>,
    Json(body): Json<CreateDownloadScanlatorChaptersJobBody>,
) -> Result<Json<Uuid>, AppError> {
    let langs = body.langs.to_owned().unwrap_or_default();
    let filter = ChaptersToDownloadFilter::ScanlatorChapters {
        scanlator: body.scanlator.to_owned(),
        amount: body.amount,
    };

    let manga_id = MangaId::from(body);

    spawn_download_chapters_job(
        source_manager,
        database,
        chapter_storage,
        settings,
        job_registry,
        manga_id,
        filter,
        langs,
        RunningJob::ScanlatorChapters,
    )
    .await
}

async fn create_refresh_library_chapters_job(
    StateExtractor(AppState {
        source_manager,
        database,
        ..
    }): StateExtractor<AppState>,
    StateExtractor(State { job_registry }): StateExtractor<State>,
) -> Result<Json<Uuid>, AppError> {
    let id = Uuid::new_v4();
    let job = RefreshLibraryJob::spawn_new(source_manager, database, RefreshTarget::Chapters);

    job_registry
        .lock()
        .await
        .insert(id, RunningJob::LibraryChapters(job));

    Ok(Json(id))
}

async fn create_refresh_library_details_job(
    StateExtractor(AppState {
        source_manager,
        database,
        chapter_storage,
        ..
    }): StateExtractor<AppState>,
    StateExtractor(State { job_registry }): StateExtractor<State>,
) -> Result<Json<Uuid>, AppError> {
    let id = Uuid::new_v4();
    let chapter_storage = chapter_storage.lock().await.clone();
    let job = RefreshLibraryJob::spawn_new(
        source_manager,
        database,
        RefreshTarget::Details(chapter_storage),
    );

    job_registry
        .lock()
        .await
        .insert(id, RunningJob::LibraryDetails(job));

    Ok(Json(id))
}

#[derive(Deserialize)]
struct GetJobParams {
    id: Uuid,
}

async fn get_job(
    StateExtractor(State { job_registry }): StateExtractor<State>,
    Path(GetJobParams { id }): Path<GetJobParams>,
) -> Result<Json<JobDetail>, AppError> {
    let mut job_registry = job_registry.lock().await;
    let job = job_registry
        .get(&id)
        .ok_or_else(|| anyhow!("couldn't find job"))?;

    let detail = JobDetail::from_job(job).await;
    if !matches!(detail, JobDetail::Pending(_)) {
        job_registry.remove(&id);
    }

    Ok(Json(detail))
}

async fn cancel_job(
    StateExtractor(State { job_registry }): StateExtractor<State>,
    Path(GetJobParams { id }): Path<GetJobParams>,
) -> Result<Json<()>, AppError> {
    let job_registry = job_registry.lock().await;
    let job = job_registry
        .get(&id)
        .ok_or_else(|| anyhow!("couldn't find job"))?;

    match job {
        RunningJob::Chapter(job) => job.cancel().await?,
        RunningJob::UnreadChapters(job) | RunningJob::ScanlatorChapters(job) => {
            job.cancel().await?
        }
        RunningJob::LibraryChapters(job) | RunningJob::LibraryDetails(job) => job.cancel().await?,
    };

    Ok(Json(()))
}

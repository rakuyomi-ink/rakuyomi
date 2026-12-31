use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::Duration;

use axum::extract::{Path, Query, State as StateExtractor};
use axum::routing::{delete, get, patch, post};
use axum::{Json, Router};
#[cfg(target_os = "android")]
use cbz_metadata_reader::{extract_metadata, MetadataError};
use futures::Future;
use log::warn;
use serde::{Deserialize, Serialize};
use shared::model::{
    ChapterId, MangaId, NotificationInformation, TrackingCandidate, TrackingService,
    TrackingSyncDirection, TrackingSyncResult,
};
use shared::usecases;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::model::{listing_response, resolve_manga_covers, Chapter, Manga};
use crate::settings::save_tracking_snapshot;
use crate::source_extractor::SourceExtractor;
use crate::state::State;
use crate::AppError;

pub fn routes() -> Router<State> {
    let router = Router::new()
        .route("/library", get(get_manga_library))
        .route("/storage-stats", get(get_storage_stats))
        .route("/find-orphan-or-read-files", get(find_orphan_or_read_files))
        .route("/delete-file", post(delete_file))
        .route("/sync-database", post(sync_database))
        .route("/check-mangas-update", post(check_mangas_update))
        .route("/count-notifications", get(get_count_notifications))
        .route("/notifications", get(get_notifications))
        .route("/notifications/{id}", delete(delete_notification))
        .route("/clear-notifications", post(clear_notifications))
        .route(
            "/{source_id}/handle-source-notification/{key}",
            post(handle_source_notification),
        )
        .route("/mangas", get(get_mangas))
        .route("/cancel-request", post(post_cancel_request))
        .route(
            "/mangas/{source_id}/{manga_id}/add-to-library",
            post(add_manga_to_library),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/remove-from-library",
            post(remove_manga_from_library),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/chapters",
            get(get_cached_manga_chapters),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/refresh-chapters",
            post(refresh_manga_chapters),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/details",
            get(get_cached_manga_details),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/refresh-details",
            post(refresh_manga_details),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/mark-as-read",
            post(mark_chapters_as_read),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/sync-read-state",
            post(sync_read_state),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/chapters/{chapter_id}/revoke",
            post(revoke_manga_chapter),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/chapters/{chapter_id}/mark-as-read",
            post(mark_chapter_as_read),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/chapters/{chapter_id}/update-last-read",
            post(update_last_read),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/preferred-scanlator",
            get(get_manga_preferred_scanlator).post(set_manga_preferred_scanlator),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/tracking",
            get(list_tracking_bindings),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/tracking/search",
            post(search_tracking_candidates),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/tracking/link",
            post(link_tracking_binding),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/tracking/sync",
            post(sync_tracking_bindings),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/tracking/{service}",
            delete(unlink_tracking_binding),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/tracking/{service}/dates",
            patch(set_tracking_dates),
        )
        .route(
            "/mangas/{source_id}/{manga_id}/viewer",
            post(set_manga_viewer),
        );

    #[cfg(target_os = "android")]
    let router = router.route(
        "/mangas/{source_id}/{manga_id}/chapters/{chapter_id}/metadata",
        get(get_chapter_metadata),
    );

    router
}

async fn get_manga_library(
    StateExtractor(State {
        database,
        source_manager,
        settings,
        chapter_storage,
        ..
    }): StateExtractor<State>,
) -> Result<Json<Vec<Manga>>, AppError> {
    let chapter_storage = chapter_storage.lock().await.clone();
    let settings = settings.lock().await.clone();
    let source_manager = source_manager.lock().await.clone();
    let library_sorting_mode = &settings.library_sorting_mode;

    let mangas =
        usecases::get_manga_library(&database, &source_manager, library_sorting_mode).await?;

    Ok(listing_response(mangas, settings.library_view_mode, &chapter_storage).await)
}

async fn get_storage_stats(
    StateExtractor(State {
        chapter_storage, ..
    }): StateExtractor<State>,
) -> Json<usecases::get_storage_stats::StorageStats> {
    let chapter_storage = chapter_storage.lock().await.clone();

    Json(usecases::get_storage_stats(&chapter_storage))
}

async fn find_orphan_or_read_files(
    StateExtractor(State {
        database,
        chapter_storage,
        ..
    }): StateExtractor<State>,
    Query(GetCleanerQuery { invalid }): Query<GetCleanerQuery>,
) -> Result<Json<FileSummary>, AppError> {
    let chapter_storage = chapter_storage.lock().await.clone();

    let paths =
        usecases::find_orphan_or_read_files(&database, &chapter_storage, invalid == "true").await?;

    let filenames: Vec<String> = paths
        .iter()
        .filter_map(|p| p.file_name()?.to_str().map(|s| s.to_string()))
        .collect();

    let mut total_size = 0u64;
    for p in paths {
        if let Ok(meta) = tokio::fs::metadata(p).await {
            total_size += meta.len();
        }
    }

    let total_text = humansize::format_size(total_size, humansize::DECIMAL);

    let summary = FileSummary {
        filenames,
        total_size,
        total_text,
    };

    Ok(Json(summary))
}

async fn delete_file(
    StateExtractor(State {
        chapter_storage, ..
    }): StateExtractor<State>,
    Json(filename): Json<String>,
) -> Result<Json<()>, AppError> {
    let chapter_storage = chapter_storage.lock().await.clone();

    match chapter_storage.delete_filename(filename, false).await {
        Ok(()) => Ok(Json(())),
        // Already gone: the caller has what it asked for.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Json(())),
        Err(e) => Err(e.into()),
    }
}
async fn sync_database(
    StateExtractor(State {
        database, settings, ..
    }): StateExtractor<State>,
    Json(args): Json<Vec<bool>>,
) -> Result<Json<usecases::sync_database::SyncResult>, AppError> {
    let accept_migrate_local = args.first().cloned().unwrap_or(false);
    let accept_replace_remote = args.get(1).cloned().unwrap_or(false);

    let settings = settings.lock().await.clone();

    let state = usecases::sync_database(
        &database,
        &settings,
        accept_migrate_local,
        accept_replace_remote,
    )
    .await?;

    Ok(Json(state))
}

#[derive(Deserialize)]
struct GetCheckMangasUpdate {
    cancel_id: Option<usize>,
}
async fn check_mangas_update(
    StateExtractor(State {
        database,
        chapter_storage,
        source_manager,
        cancel_token_store,
        ..
    }): StateExtractor<State>,
    Query(GetCheckMangasUpdate { cancel_id }): Query<GetCheckMangasUpdate>,
) -> Result<Json<()>, AppError> {
    let chapter_storage = chapter_storage.lock().await.clone();
    let source_manager = source_manager.lock().await.clone();
    let token = create_token(cancel_token_store, cancel_id).await;

    let _ =
        usecases::check_mangas_update(&token.0, &database, &chapter_storage, &source_manager).await;

    Ok(Json(()))
}

#[derive(Deserialize)]
struct GetCleanerQuery {
    invalid: String,
}

#[derive(Serialize)]
struct FileSummary {
    filenames: Vec<String>,
    total_size: u64,
    total_text: String,
}

#[derive(Deserialize)]
struct GetMangasQuery {
    cancel_id: Option<usize>,
    exclude: Option<String>,
    q: String,
    page: Option<i32>,
}

async fn get_mangas(
    StateExtractor(State {
        database,
        source_manager,
        cancel_token_store,
        chapter_storage,
        settings,
        ..
    }): StateExtractor<State>,
    Query(GetMangasQuery {
        cancel_id,
        exclude,
        q,
        page,
    }): Query<GetMangasQuery>,
) -> Result<Json<(Vec<Manga>, Vec<usecases::search_mangas::SearchError>, bool)>, AppError> {
    let chapter_storage = chapter_storage.lock().await.clone();
    let settings = settings.lock().await.clone();
    let source_manager = source_manager.lock().await.clone();
    let token = create_token(cancel_token_store, cancel_id).await;

    let exclude = exclude.map(|v| {
        v.split(",")
            .map(|x| x.trim().to_string())
            .collect::<Vec<_>>()
    });

    let page = page.unwrap_or(1).max(1);

    let (mut mangas, errors, has_next_page) =
        cancel_after(&token.0, Duration::from_secs(59), |token| {
            usecases::search_mangas(
                &source_manager,
                &database,
                &chapter_storage,
                &settings,
                token,
                q,
                &exclude,
                page,
                30,
            )
        })
        .await
        .map_err(AppError::from_search_mangas_error)?;

    if settings.search_view_mode != shared::settings::SearchViewMode::Base {
        resolve_manga_covers(&mut mangas, &chapter_storage).await;
    }

    let results = mangas.into_iter().map(Manga::from).collect();

    Ok(Json((results, errors, has_next_page)))
}

async fn post_cancel_request(
    StateExtractor(State {
        cancel_token_store, ..
    }): StateExtractor<State>,
    Json(cancel_id): Json<usize>,
) -> Result<Json<()>, AppError> {
    let mut store = cancel_token_store.lock().await;
    if let Some(token) = store.remove(&cancel_id) {
        if !token.is_cancelled() {
            token.cancel();
        }
    }

    Ok(Json(()))
}

#[derive(Deserialize)]
struct NotificationParams {
    id: i32,
}

#[derive(Deserialize)]
struct MangaChaptersPathParams {
    source_id: String,
    manga_id: String,
}

#[derive(Deserialize)]
struct MangaMarkChaptersAsRead {
    range: String,
    state: bool,
}

impl From<MangaChaptersPathParams> for MangaId {
    fn from(value: MangaChaptersPathParams) -> Self {
        MangaId::from_strings(value.source_id, value.manga_id)
    }
}

async fn add_manga_to_library(
    StateExtractor(State {
        database,
        chapter_storage,
        source_manager,
        settings,
        ..
    }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
) -> Result<Json<()>, AppError> {
    let manga_id = MangaId::from(params);

    // Snapshot the flag instead of holding the guard: this handler needs
    // chapter_storage below, and holding settings while taking storage is the
    // half of the cycle the other handlers avoid.
    let cron_check_enabled = settings.lock().await.enabled_cron_check_mangas_update;

    usecases::add_manga_to_library(&database, manga_id).await?;

    if cron_check_enabled {
        let db = database.clone();
        let cs = chapter_storage.lock().await.clone();
        let sm = source_manager.lock().await.clone();
        let settings = settings.lock().await.clone();

        tokio::spawn(async move {
            shared::usecases::run_manga_cron(&db, &cs, &sm, &settings).await;
        });
    }

    Ok(Json(()))
}

async fn get_count_notifications(
    StateExtractor(State { database, .. }): StateExtractor<State>,
) -> Result<Json<i32>, AppError> {
    let count = usecases::get_count_notifications(&database).await?;

    Ok(Json(count))
}

async fn get_notifications(
    StateExtractor(State {
        database,
        chapter_storage,
        ..
    }): StateExtractor<State>,
) -> Result<Json<Vec<NotificationInformation>>, AppError> {
    let chapter_storage = chapter_storage.lock().await.clone();

    let rows = usecases::get_notifications(&database, &chapter_storage).await?;

    Ok(Json(rows))
}

async fn delete_notification(
    StateExtractor(State { database, .. }): StateExtractor<State>,
    Path(params): Path<NotificationParams>,
) -> Result<Json<()>, AppError> {
    usecases::delete_notification(&database, params.id).await?;

    Ok(Json(()))
}

async fn clear_notifications(
    StateExtractor(State { database, .. }): StateExtractor<State>,
) -> Result<Json<()>, AppError> {
    usecases::clear_notifications(&database).await?;

    Ok(Json(()))
}

#[derive(Deserialize)]
struct HandleSourceNotificationParams {
    key: String,
}
async fn handle_source_notification(
    StateExtractor(State {
        cancel_token_store, ..
    }): StateExtractor<State>,
    SourceExtractor(source): SourceExtractor,
    Path(params): Path<HandleSourceNotificationParams>,
    Query(GetCheckMangasUpdate { cancel_id }): Query<GetCheckMangasUpdate>,
) -> Result<Json<()>, AppError> {
    let token = create_token(cancel_token_store, cancel_id).await;

    cancel_after(&token.0, Duration::from_secs(120), |token| {
        source.handle_notification_next(token, params.key)
    })
    .await?;

    Ok(Json(()))
}

async fn remove_manga_from_library(
    StateExtractor(State {
        database,
        chapter_storage,
        settings,
        ..
    }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
) -> Result<Json<()>, AppError> {
    let manga_id = MangaId::from(params);
    // Copy the flag and release the settings lock before the long-running
    // removal work, so concurrent settings access isn't blocked.
    let delete_downloaded_on_remove = settings.lock().await.delete_downloaded_on_remove;
    let chapter_storage = chapter_storage.lock().await.clone();

    usecases::remove_manga_from_library(
        &database,
        &chapter_storage,
        delete_downloaded_on_remove,
        manga_id,
    )
    .await?;

    Ok(Json(()))
}

async fn get_cached_manga_chapters(
    StateExtractor(State {
        database,
        chapter_storage,
        settings,
        ..
    }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
) -> Result<Json<Vec<Chapter>>, AppError> {
    let manga_id = MangaId::from(params);

    let chapter_storage = chapter_storage.lock().await.clone();
    let ram_storage_enabled = settings.lock().await.ram_storage_enabled;
    let chapters = usecases::get_cached_manga_chapters(
        &database,
        &chapter_storage,
        &manga_id,
        ram_storage_enabled,
    )
    .await?;

    let chapters = chapters.into_iter().map(Chapter::from).collect();

    Ok(Json(chapters))
}

async fn refresh_manga_chapters(
    StateExtractor(State {
        database,
        cancel_token_store,
        ..
    }): StateExtractor<State>,
    SourceExtractor(source): SourceExtractor,
    Path(params): Path<MangaChaptersPathParams>,
    Json(cancel_id): Json<Option<usize>>,
) -> Result<Json<()>, AppError> {
    let manga_id = MangaId::from(params);

    let token = create_token(cancel_token_store, cancel_id).await;

    usecases::refresh_manga_chapters(&token.0, &database, &source, &manga_id, 60).await?;

    Ok(Json(()))
}

async fn get_cached_manga_details(
    StateExtractor(State {
        database,
        chapter_storage,
        cancel_token_store,
        ..
    }): StateExtractor<State>,
    SourceExtractor(source): SourceExtractor,
    Path(params): Path<MangaChaptersPathParams>,
    Query(GetCheckMangasUpdate { cancel_id }): Query<GetCheckMangasUpdate>,
) -> Result<Json<(shared::source::model::Manga, f64)>, AppError> {
    let manga_id = MangaId::from(params);

    let chapter_storage = chapter_storage.lock().await.clone();

    let token = create_token(cancel_token_store, cancel_id).await;

    let manga = usecases::get_cached_manga_details(
        &token.0,
        &database,
        &chapter_storage,
        &source,
        manga_id,
    )
    .await?;

    if let Some(manga) = manga {
        Ok(Json(manga))
    } else {
        Err(AppError::NotFound)
    }
}

async fn refresh_manga_details(
    StateExtractor(State {
        database,
        chapter_storage,
        cancel_token_store,
        ..
    }): StateExtractor<State>,
    SourceExtractor(source): SourceExtractor,
    Path(params): Path<MangaChaptersPathParams>,
    Json(cancel_id): Json<Option<usize>>,
) -> Result<Json<()>, AppError> {
    let manga_id = MangaId::from(params);

    let chapter_storage = chapter_storage.lock().await.clone();
    let token = create_token(cancel_token_store, cancel_id).await;

    usecases::refresh_manga_details(
        &token.0,
        &database,
        &chapter_storage,
        &source,
        &manga_id,
        60,
    )
    .await?;

    Ok(Json(()))
}

async fn sync_read_state(
    StateExtractor(State { database, .. }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
) -> Result<Json<u64>, AppError> {
    let manga_id = MangaId::from(params);

    let marked = usecases::sync_read_state_with_same_title(&database, &manga_id).await?;

    Ok(Json(marked))
}

async fn mark_chapters_as_read(
    StateExtractor(State {
        database,
        chapter_storage,
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
    Json(MangaMarkChaptersAsRead { range, state }): Json<MangaMarkChaptersAsRead>,
) -> Result<Json<Option<usize>>, AppError> {
    let manga_id = MangaId::from(params);

    let (delete_downloaded_after_read, tracking_auto_sync) = {
        let settings = settings.lock().await;
        (
            settings.delete_downloaded_after_read,
            settings.tracking_auto_sync,
        )
    };
    let chapter_storage = chapter_storage.lock().await.clone();

    let count = usecases::mark_chapters_as_read(
        &database,
        &chapter_storage,
        delete_downloaded_after_read,
        &manga_id,
        &range,
        state,
    )
    .await?;
    if tracking_auto_sync {
        spawn_tracking_sync_after_local_update(database, settings, settings_path, manga_id);
    }

    Ok(Json(count))
}

#[derive(Deserialize)]
struct DownloadMangaChapterParams {
    source_id: String,
    manga_id: String,
    chapter_id: String,
}

impl From<DownloadMangaChapterParams> for ChapterId {
    fn from(value: DownloadMangaChapterParams) -> Self {
        ChapterId::from_strings(value.source_id, value.manga_id, value.chapter_id)
    }
}

#[derive(Deserialize)]
struct RevokeMangaChapterQuery {
    use_ram: Option<bool>,
}
async fn revoke_manga_chapter(
    StateExtractor(State {
        chapter_storage, ..
    }): StateExtractor<State>,
    Path(params): Path<DownloadMangaChapterParams>,
    Query(query): Query<RevokeMangaChapterQuery>,
) -> Result<Json<bool>, AppError> {
    let chapter_id = ChapterId::from(params);
    let chapter_storage = chapter_storage.lock().await.clone();

    let result = usecases::revoke_manga_chapter(
        &chapter_storage,
        &chapter_id,
        query.use_ram.unwrap_or(false),
    )
    .await?;

    Ok(Json(result))
}

/// Returns the ComicInfo.xml metadata of a downloaded chapter, in the shape
/// expected by KOReader's document properties. Only available on Android,
/// where the `cbz_metadata_reader` binary cannot be executed (noexec storage).
#[cfg(target_os = "android")]
async fn get_chapter_metadata(
    StateExtractor(State {
        chapter_storage, ..
    }): StateExtractor<State>,
    Path(params): Path<DownloadMangaChapterParams>,
) -> Result<Json<cbz_metadata_reader::KoReaderMetadata>, AppError> {
    let chapter_id = ChapterId::from(params);

    let path = {
        let storage = chapter_storage.lock().await;
        match storage.get_stored_chapter_and_errors(&chapter_id, true) {
            Ok(Some((path, _))) => Some(path),
            _ => storage
                .get_stored_chapter_and_errors(&chapter_id, false)?
                .map(|(path, _)| path),
        }
    };

    let Some(path) = path else {
        return Err(AppError::NotFound);
    };

    let metadata = tokio::task::spawn_blocking(move || extract_metadata(&path))
        .await?
        .map_err(|err| match err {
            MetadataError::MissingComicInfo => AppError::NotFound,
            MetadataError::Other(inner) => AppError::from(inner),
        })?;

    Ok(Json(metadata))
}

#[derive(Deserialize)]
struct MarkChapterAsReadBody {
    state: Option<bool>,
}
async fn mark_chapter_as_read(
    StateExtractor(State {
        database,
        settings,
        settings_path,
        chapter_storage,
        ..
    }): StateExtractor<State>,
    Path(params): Path<DownloadMangaChapterParams>,
    Json(MarkChapterAsReadBody { state }): Json<MarkChapterAsReadBody>,
) -> Result<Json<()>, AppError> {
    let chapter_id = ChapterId::from(params);

    let (delete_downloaded_after_read, tracking_auto_sync) = {
        let settings = settings.lock().await;
        (
            settings.delete_downloaded_after_read,
            settings.tracking_auto_sync,
        )
    };
    let chapter_storage = chapter_storage.lock().await.clone();

    usecases::mark_chapter_as_read(
        &database,
        &chapter_storage,
        delete_downloaded_after_read,
        &chapter_id,
        state,
    )
    .await?;
    if tracking_auto_sync {
        spawn_tracking_sync_after_local_update(
            database,
            settings,
            settings_path,
            chapter_id.manga_id().clone(),
        );
    }

    Ok(Json(()))
}

async fn update_last_read(
    StateExtractor(State {
        database,
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Path(params): Path<DownloadMangaChapterParams>,
) -> Result<Json<()>, AppError> {
    let chapter_id = ChapterId::from(params);

    let tracking_auto_sync = {
        let settings = settings.lock().await;

        settings.tracking_auto_sync
    };

    usecases::update_last_read_chapter(&database, &chapter_id).await?;
    if tracking_auto_sync {
        spawn_tracking_sync_after_local_update(
            database,
            settings,
            settings_path,
            chapter_id.manga_id().clone(),
        );
    }

    Ok(Json(()))
}

// Scanlator preference handlers
#[derive(Deserialize)]
struct SetPreferredScanlatorBody {
    preferred_scanlator: Option<String>,
}

async fn get_manga_preferred_scanlator(
    StateExtractor(State { database, .. }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
) -> Result<Json<Option<String>>, AppError> {
    let manga_id = MangaId::from(params);

    let preferred_scanlator = usecases::get_manga_preferred_scanlator(&database, &manga_id).await?;

    Ok(Json(preferred_scanlator))
}

async fn set_manga_preferred_scanlator(
    StateExtractor(State { database, .. }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
    Json(body): Json<SetPreferredScanlatorBody>,
) -> Result<Json<()>, AppError> {
    let manga_id = MangaId::from(params);

    usecases::set_manga_preferred_scanlator(&database, manga_id, body.preferred_scanlator).await?;

    Ok(Json(()))
}

async fn list_tracking_bindings(
    StateExtractor(State { database, .. }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
) -> Result<Json<Vec<shared::model::TrackingBinding>>, AppError> {
    let manga_id = MangaId::from(params);

    Ok(Json(
        usecases::list_tracking_bindings(&database, &manga_id).await?,
    ))
}

#[derive(Deserialize)]
struct SearchTrackingCandidatesBody {
    service: TrackingService,
    query: String,
}

async fn search_tracking_candidates(
    StateExtractor(State {
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Json(body): Json<SearchTrackingCandidatesBody>,
) -> Result<Json<Vec<TrackingCandidate>>, AppError> {
    let mut snapshot = settings.lock().await.clone();
    let results =
        usecases::search_tracking_candidates(&mut snapshot, body.service, &body.query).await?;

    save_tracking_snapshot(&settings, &settings_path, &snapshot).await?;

    Ok(Json(results))
}

async fn link_tracking_binding(
    StateExtractor(State {
        database,
        chapter_storage,
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
    Json(candidate): Json<TrackingCandidate>,
) -> Result<Json<()>, AppError> {
    let manga_id = MangaId::from(params);

    usecases::link_tracking_binding(&database, &manga_id, &candidate).await?;

    let chapter_storage = chapter_storage.lock().await.clone();
    let chapters = database
        .find_cached_chapters(&manga_id, &chapter_storage, true)
        .await?;

    let mut snapshot = settings.lock().await.clone();
    if let Err(error) = usecases::sync_manga_tracking_after_link(
        &database,
        chapters,
        &mut snapshot,
        &manga_id,
        candidate.service,
    )
    .await
    {
        warn!(
            "linked manga {} to {} but could not sync progress: {error}",
            manga_id.value(),
            candidate.service.display_name()
        );
    }
    let _ = save_tracking_snapshot(&settings, &settings_path, &snapshot).await;

    Ok(Json(()))
}

// Viewer preference handlers
#[derive(Deserialize)]
struct SetViewerBody {
    viewer: Option<i64>,
}

async fn set_manga_viewer(
    StateExtractor(State { database, .. }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
    Json(body): Json<SetViewerBody>,
) -> Result<Json<()>, AppError> {
    let manga_id = MangaId::from(params);

    if let Some(viewer) = body.viewer {
        if !(0..=4).contains(&viewer) {
            return Err(AppError::Other(anyhow::anyhow!(
                "Invalid viewer value: {}. Must be between 0 and 4.",
                viewer
            )));
        }
    }

    usecases::set_manga_viewer(&database, manga_id, body.viewer).await?;

    Ok(Json(()))
}

#[derive(Deserialize)]
struct SyncTrackingBindingsBody {
    service: Option<TrackingService>,
    direction: TrackingSyncDirection,
}

async fn sync_tracking_bindings(
    StateExtractor(State {
        database,
        chapter_storage,
        settings,
        settings_path,
        ..
    }): StateExtractor<State>,
    Path(params): Path<MangaChaptersPathParams>,
    Json(body): Json<SyncTrackingBindingsBody>,
) -> Result<Json<Vec<TrackingSyncResult>>, AppError> {
    let manga_id = MangaId::from(params);
    let chapter_storage = chapter_storage.lock().await.clone();
    let mut snapshot = settings.lock().await.clone();

    let results = usecases::sync_manga_tracking(
        &database,
        &chapter_storage,
        &mut snapshot,
        &manga_id,
        body.service,
        body.direction,
    )
    .await?;

    save_tracking_snapshot(&settings, &settings_path, &snapshot).await?;

    Ok(Json(results))
}

#[derive(Deserialize)]
struct TrackingBindingPathParams {
    source_id: String,
    manga_id: String,
    service: String,
}

async fn unlink_tracking_binding(
    StateExtractor(State { database, .. }): StateExtractor<State>,
    Path(params): Path<TrackingBindingPathParams>,
) -> Result<Json<()>, AppError> {
    let service: TrackingService = params.service.parse()?;
    let manga_id = MangaId::from_strings(params.source_id, params.manga_id);

    usecases::unlink_tracking_binding(&database, &manga_id, service).await?;

    Ok(Json(()))
}

#[derive(Deserialize)]
struct SetTrackingDatesBody {
    started_at: Option<i64>,
    completed_at: Option<i64>,
}

async fn set_tracking_dates(
    StateExtractor(State { database, .. }): StateExtractor<State>,
    Path(params): Path<TrackingBindingPathParams>,
    Json(body): Json<SetTrackingDatesBody>,
) -> Result<Json<()>, AppError> {
    let service: TrackingService = params.service.parse()?;
    let manga_id = MangaId::from_strings(params.source_id, params.manga_id);

    database
        .set_tracking_dates(&manga_id, service, body.started_at, body.completed_at)
        .await?;

    Ok(Json(()))
}

static TRACKING_SYNC_STATE: LazyLock<StdMutex<HashMap<String, bool>>> =
    LazyLock::new(|| StdMutex::new(HashMap::new()));

fn lock_sync_state() -> std::sync::MutexGuard<'static, HashMap<String, bool>> {
    TRACKING_SYNC_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn spawn_tracking_sync_after_local_update(
    database: Arc<shared::database::Database>,
    settings: Arc<Mutex<shared::settings::Settings>>,
    settings_path: std::path::PathBuf,
    manga_id: MangaId,
) {
    let source_id = manga_id.source_id().value();
    let key = format!("{}:{source_id}:{}", source_id.len(), manga_id.value());
    spawn_coalesced(key, Duration::from_millis(500), move || {
        let database = database.clone();
        let settings = settings.clone();
        let settings_path = settings_path.clone();
        let manga_id = manga_id.clone();
        async move {
            let manga_id = manga_id.clone();
            let mut snapshot = settings.lock().await.clone();
            if !snapshot.tracking_auto_sync {
                return;
            }
            if let Err(err) =
                usecases::sync_manga_tracking_push(&database, &mut snapshot, &manga_id).await
            {
                let id = manga_id.value();
                warn!("tracking auto-sync failed for {:?}: {err:#}", id);
            } else {
                let _ = save_tracking_snapshot(&settings, &settings_path, &snapshot).await;
            }
        }
    });
}

fn spawn_coalesced<F, Fut>(key: String, debounce: Duration, mut run: F)
where
    F: FnMut() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut map = lock_sync_state();
    if map.insert(key.clone(), true).is_some() {
        return;
    }
    map.insert(key.clone(), false);
    drop(map);
    let cleanup = Cleanup { key, armed: true };
    tokio::spawn(async move {
        let mut cleanup = cleanup;
        loop {
            tokio::time::sleep(debounce).await;
            lock_sync_state().insert(cleanup.key.clone(), false);
            run().await;
            let mut map = lock_sync_state();
            if !map.remove(&cleanup.key).unwrap_or(false) {
                cleanup.armed = false;
                return;
            }
            map.insert(cleanup.key.clone(), false);
        }
    });
}

struct Cleanup {
    key: String,
    armed: bool,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        if self.armed {
            lock_sync_state().remove(&self.key);
        }
    }
}

type CancelTokenStore =
    std::sync::Arc<tokio::sync::Mutex<std::collections::HashMap<usize, CancellationToken>>>;
struct TokenGuard(CancellationToken, CancelTokenStore, Option<usize>);

impl Drop for TokenGuard {
    fn drop(&mut self) {
        if let Some(cancel_id) = self.2 {
            let store = self.1.clone();

            tokio::spawn(async move {
                let mut store = store.lock().await;
                store.remove(&cancel_id);
            });
        }
    }
}

async fn create_token(
    cancel_token_store: CancelTokenStore,
    cancel_id: Option<usize>,
) -> TokenGuard {
    let token = CancellationToken::new();

    if let Some(cancel_id) = cancel_id {
        {
            let mut store = cancel_token_store.lock().await;
            let old = store.insert(cancel_id, token.clone());
            if old.is_some() {
                warn!("cancel token already in use: {}", cancel_id);
            }
        }
    }

    TokenGuard(token, cancel_token_store, cancel_id)
}

async fn cancel_after<F, Fut>(token: &CancellationToken, duration: Duration, f: F) -> Fut::Output
where
    Fut: Future,
    F: FnOnce(CancellationToken) -> Fut + Send,
{
    let future = f(token.clone());

    let token = token.clone();
    let request_cancellation_handle = tokio::spawn(async move {
        tokio::time::sleep(duration).await;

        warn!("cancellation requested!");
        token.cancel();
    });

    let result = future.await;

    request_cancellation_handle.abort();

    result
}

#[cfg(test)]
#[tokio::test]
async fn tracking_sync_worker_coalesces_and_reruns_sequentially() {
    use tokio::sync::mpsc;

    let key = "test:coalesce".to_string();
    lock_sync_state().remove(&key);
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut runs = 0;
    let run = move || {
        runs += 1;
        let (n, tx) = (runs, tx.clone());
        async move {
            tx.send(n).unwrap();
            if n == 1 {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    spawn_coalesced(key.clone(), Duration::from_millis(10), run);
    spawn_coalesced(key.clone(), Duration::ZERO, || async {});
    spawn_coalesced(key.clone(), Duration::ZERO, || async {});
    assert_eq!(rx.recv().await, Some(1));
    spawn_coalesced(key.clone(), Duration::ZERO, || async {});
    spawn_coalesced(key.clone(), Duration::ZERO, || async {});
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(rx.try_recv().is_err());
    assert_eq!(rx.recv().await, Some(2));
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(lock_sync_state().is_empty() && rx.try_recv().is_err());
}

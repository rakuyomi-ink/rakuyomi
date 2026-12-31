use crate::{
    chapter_storage::ChapterStorage,
    database::Database,
    model::{Manga, MangaId, MangaInformation, MangaState, SourceInformation},
    settings::{SearchViewMode, Settings},
    source::Source,
    source_collection::SourceCollection,
};
use futures::{stream, StreamExt};
use log::warn;
use tokio::time::timeout;
use tokio::time::Duration;
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

const CONCURRENT_SEARCH_REQUESTS: usize = 5;
const CONCURRENT_POSTER_DOWNLOADS: usize = 4;
const POSTER_DOWNLOAD_TIMEOUT_SECS: u64 = 10;
const POSTER_PHASE_BUDGET_SECS: u64 = 40;

type SourceResult = (
    SourceInformation,
    Vec<MangaInformation>,
    Option<SearchError>,
    bool,
    Source,
);

#[derive(serde::Serialize, serde::Deserialize, Debug)]
pub struct SearchError {
    pub source_id: String,
    pub reason: String,
}

#[allow(clippy::too_many_arguments)]
pub async fn search_mangas(
    source_collection: &impl SourceCollection,
    db: &Database,
    chapter_storage: &ChapterStorage,
    settings: &Settings,
    cancellation_token: CancellationToken,
    query: String,
    exclude: &Option<Vec<String>>,
    page: i32,
    seconds: u64,
) -> Result<(Vec<Manga>, Vec<SearchError>, bool), Error> {
    // FIXME this looks awful
    let query = &query;

    // FIXME this kinda of works because cloning a source is cheap
    // (it has internal mutability yadda yadda).
    // we can't keep `source_collection` alive across async await points
    // because lifetimes fuckery
    let sources = source_collection
        .sources()
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();

    let source_results: Vec<SourceResult> = stream::iter(sources)
        .map(|source| {
            let cancellation_token = cancellation_token.clone();
            let query = query.to_string();

            async move {
                if exclude
                    .as_ref()
                    .map(|exclude| exclude.contains(&source.manifest().info.id))
                    .unwrap_or(false)
                {
                    let source_info = source.manifest().into();
                    return (source_info, vec![], None, false, source);
                }

                let token = cancellation_token.child_token();

                let fetch_task = async { source.search_mangas(token.clone(), query, page).await };

                let (manga_informations, has_next, error) =
                    match timeout(Duration::from_secs(seconds), fetch_task).await {
                        Ok(Ok((source_mangas, has_next_page))) => (
                            source_mangas
                                .into_iter()
                                .map(MangaInformation::from)
                                .collect(),
                            has_next_page,
                            None,
                        ),

                        Ok(Err(e)) => {
                            warn!(
                                "failed to search mangas from source {}: {:#}",
                                source.manifest().info.id,
                                e
                            );

                            (
                                vec![],
                                false,
                                Some(SearchError {
                                    source_id: source.manifest().info.id.clone(),
                                    reason: format!("{e:#}"),
                                }),
                            )
                        }

                        Err(_) => {
                            token.cancel();

                            (
                                vec![],
                                false,
                                Some(SearchError {
                                    source_id: source.manifest().info.id.clone(),
                                    reason: "timeout".to_string(),
                                }),
                            )
                        }
                    };

                // Write through to the database
                let _ = db
                    .upsert_cached_manga_information(&manga_informations)
                    .await;

                let source_info = source.manifest().into();
                (source_info, manga_informations, error, has_next, source)
            }
        })
        .buffered(CONCURRENT_SEARCH_REQUESTS)
        .collect::<Vec<_>>()
        .await;

    if settings.search_view_mode != SearchViewMode::Base {
        let poster_items: Vec<(Source, MangaId, url::Url)> = source_results
            .iter()
            .flat_map(|(_, mangas, _, _, source)| {
                mangas.iter().filter_map(|info| {
                    info.cover_url
                        .as_ref()
                        .map(|url| (source.clone(), info.id.clone(), url.clone()))
                })
            })
            .collect();
        let _ = timeout(
            Duration::from_secs(POSTER_PHASE_BUDGET_SECS),
            stream::iter(poster_items).for_each_concurrent(
                CONCURRENT_POSTER_DOWNLOADS,
                |(source, id, url)| {
                    let chapter_storage = chapter_storage.clone();
                    let token = cancellation_token.clone();
                    async move {
                        let _ = timeout(
                            Duration::from_secs(POSTER_DOWNLOAD_TIMEOUT_SECS),
                            chapter_storage.cached_poster(&token, &id, || {
                                source.get_image_request(url.clone(), None)
                            }),
                        )
                        .await;
                    }
                },
            ),
        )
        .await;
    }

    let mut errors: Vec<SearchError> = vec![];
    let mut has_next_page = false;
    for (_, _, error, has_next, _) in &source_results {
        if let Some(error) = error {
            errors.push(SearchError {
                source_id: error.source_id.clone(),
                reason: error.reason.clone(),
            });
        }
        if *has_next {
            has_next_page = true;
        }
    }

    let all_manga_ids: Vec<MangaId> = source_results
        .iter()
        .flat_map(|(_, mangas, _, _, _)| mangas.iter().map(|manga| manga.id.clone()))
        .collect();
    let unread_counts_map = db
        .fetch_unread_chapter_counts_minimal(&all_manga_ids)
        .await
        .unwrap_or_default();

    let mut mangas: Vec<Manga> = Vec::new();
    for (source_information, manga_informations, _, _, _) in source_results {
        for manga in manga_informations {
            let (unread_count, last_read, in_library) = unread_counts_map
                .get(&manga.id)
                .copied()
                .unwrap_or((None, None, false));
            mangas.push(Manga {
                source_information: source_information.clone(),
                information: manga,
                state: MangaState::default(),
                unread_chapters_count: unread_count,
                last_read,
                in_library,
                state_viewer: false,
            });
        }
    }

    mangas.sort_by_cached_key(|manga| {
        manga
            .information
            .title
            .as_deref()
            .unwrap_or_default()
            .nfkc()
            .flat_map(char::to_lowercase)
            .collect::<String>()
    });

    Ok((mangas, errors, has_next_page))
}

#[derive(thiserror::Error, Debug)]
pub enum Error {
    #[error("an error occurred while fetching search results from the source")]
    SourceError(#[source] anyhow::Error),
}

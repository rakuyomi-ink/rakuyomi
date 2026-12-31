use anyhow::Result;
use tokio_util::sync::CancellationToken;

use crate::{
    chapter_storage::ChapterStorage, database::Database, model::MangaId, source::Source,
    util::path_to_file_url,
};

pub async fn get_cached_manga_details(
    token: &CancellationToken,
    db: &Database,
    chapter_storage: &ChapterStorage,
    source: &Source,
    id: MangaId,
) -> Result<Option<(crate::source::model::Manga, f64)>> {
    match db.find_cached_manga_details(&id).await? {
        Some((mut details, per_read)) => {
            if let Some(url) = &details.cover_url {
                match chapter_storage
                    .cached_poster(token, &id, || {
                        source.get_image_request(url.to_owned(), None)
                    })
                    .await
                {
                    Ok(output) => {
                        details.url = path_to_file_url(&output);
                    }
                    Err(err) => {
                        log::warn!("failed to cache poster for {}: {:#}", id.value(), err);
                    }
                }
            }

            Ok(Some((details, per_read)))
        }
        None => Ok(None),
    }
}

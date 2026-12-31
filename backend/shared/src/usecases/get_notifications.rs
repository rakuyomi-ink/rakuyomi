use anyhow::Result;

use crate::{
    chapter_storage::ChapterStorage, database::Database, model::NotificationInformation,
    util::path_to_file_url,
};

pub async fn get_notifications(
    db: &Database,
    chapter_storage: &ChapterStorage,
) -> Result<Vec<NotificationInformation>> {
    let poster_index = chapter_storage.poster_index().await;
    let mut notifications = db.get_notifications().await?;

    for notify in &mut notifications {
        if let Some(cover) = poster_index
            .path_for(notify.chapter_id.manga_id())
            .and_then(|path| path_to_file_url(&path))
        {
            notify.manga_cover = Some(cover);
        }
    }

    Ok(notifications)
}

use anyhow::{bail, Context, Result};

use crate::{
    chapter_storage::ChapterStorage,
    database::Database,
    model::{Chapter, ChapterId, MangaId},
    usecases::revoke_manga_chapter::revoke_manga_chapter,
};

/// Sets the read state of the chapters selected by `text` (a comma-separated
/// list of chapter numbers and ranges; an empty string selects every
/// chapter). Returns the remaining unread chapter count, when known. When
/// marking as read and `delete_downloaded_after_read` is enabled, the
/// selected chapters' downloaded files are deleted on a best-effort basis.
pub async fn mark_chapters_as_read(
    db: &Database,
    chapter_storage: &ChapterStorage,
    delete_downloaded_after_read: bool,
    manga_id: &MangaId,
    text: &str,
    state: bool,
) -> Result<Option<usize>> {
    let chapters = super::get_cached_manga_chapters(db, chapter_storage, manga_id, false).await?;

    let selected_ids = parse_chapter_ranges(&chapters, text)?;

    let unread_count = db
        .set_chapters_read_state(manga_id, &selected_ids, state)
        .await?;

    if state && delete_downloaded_after_read {
        for chapter_id in &selected_ids {
            let _ = revoke_manga_chapter(chapter_storage, chapter_id, false).await;
        }
    }

    Ok(unread_count)
}

fn parse_chapter_ranges(chapters: &[Chapter], text: &str) -> Result<Vec<ChapterId>> {
    if text.trim().is_empty() {
        return Ok(chapters.iter().map(|c| c.information.id.clone()).collect());
    }

    let mut numbered: Vec<(f64, &Chapter)> = Vec::new();
    let mut unnumbered: Vec<&Chapter> = Vec::new();
    for ch in chapters {
        match ch.information.chapter_number {
            Some(n) if n.is_finite() => numbered.push((n as f64, ch)),
            Some(_) => bail!(
                "chapter {} has a non-finite chapter number",
                ch.information.id.value()
            ),
            None => unnumbered.push(ch),
        }
    }
    numbered.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

    let mut output = Vec::<ChapterId>::new();

    for part in text.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()) {
        if let Some((start_raw, stop_raw)) = part.split_once('-') {
            let start = start_raw.trim();
            let stop = stop_raw.trim();

            let start_val: f64 = start.parse().context("Invalid float range start")?;
            let stop_val: f64 = stop.parse().context("Invalid float range stop")?;

            if start_val > stop_val {
                bail!("Invalid range {}: start > stop", part);
            }

            for (key, ch) in numbered.iter().copied() {
                if key >= start_val && key <= stop_val {
                    output.push(ch.information.id.clone());
                }
            }
        } else {
            let key = part.trim();

            let matching: Vec<&Chapter> = numbered
                .iter()
                .filter(|(n, _)| key.parse::<f64>().map(|k| *n == k).unwrap_or(false))
                .map(|(_, ch)| *ch)
                .chain(
                    unnumbered
                        .iter()
                        .copied()
                        .filter(|ch| ch.information.id.value() == key),
                )
                .collect();
            if matching.is_empty() {
                bail!("Can't find chapter {}", key);
            }
            output.extend(matching.into_iter().map(|ch| ch.information.id.clone()));
        }
    }

    Ok(output)
}

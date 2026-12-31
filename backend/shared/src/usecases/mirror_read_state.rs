use anyhow::Result;

use crate::{
    database::Database,
    model::{ChapterId, MangaId},
};

/// Syncs the read state of `manga_id` with every other library entry that has
/// an exactly equal title and comes from a different source, in both
/// directions.
///
/// Triggered by the user from the entry's menu: what is marked read on this
/// entry is marked read on each sibling, and what is already read on a sibling
/// is marked read here. Only `read = true` ever propagates, and only to chapter
/// numbers the destination currently has: a chapter absent on one side never
/// unmarks progress made on the other. Nothing happens when `manga_id` is not
/// in the library.
///
/// The siblings' reading status rows are not touched, so an entry the user was
/// not reading does not appear to move. The triggered entry's own status is
/// recomputed from its progress, the same as after any other read-state write.
/// A tracking service is not contacted here, but a sibling's own progress
/// snapshot does count mirrored rows, so a later push for that entry reports
/// them.
///
/// Returns how many chapter rows were newly marked.
pub async fn sync_read_state_with_same_title(db: &Database, manga_id: &MangaId) -> Result<u64> {
    let siblings = db.get_library_siblings_by_title(manga_id).await?;

    let mut group = vec![manga_id.clone()];
    group.extend(siblings);

    let marked = if group.len() > 1 {
        sync_group_to_fixed_point(db, &group).await?
    } else {
        0
    };

    // Unconditional on purpose: a retry after a partial run can find no new
    // row to mark while the triggered entry's status still needs to catch up,
    // including when its sibling has since been removed.
    db.sync_reading_status_with_progress(manga_id.source_id().value(), manga_id.value())
        .await?;

    Ok(marked)
}

/// Marks the group read until a full pass marks nothing new.
///
/// One pass is not enough when a same-source pair is in the group: the write
/// refuses that pair, so progress may need a relay through a different-source
/// entry, and whether one pass suffices depends on the order the siblings come
/// back in. Repeating until no row moves makes the result independent of that.
async fn sync_group_to_fixed_point(db: &Database, group: &[MangaId]) -> Result<u64> {
    let mut total = 0;
    loop {
        let mut marked = 0;
        for source in group {
            marked += mark_from_source(db, source, group).await?;
        }
        total += marked;
        if marked == 0 {
            return Ok(total);
        }
    }
}

/// Marks on every other entry of `group` what `source` currently has read.
async fn mark_from_source(db: &Database, source: &MangaId, group: &[MangaId]) -> Result<u64> {
    let read_ids = read_chapter_ids_of(db, source).await?;
    if read_ids.is_empty() {
        return Ok(0);
    }

    let mut marked = 0;
    for sibling in group {
        if sibling == source {
            continue;
        }
        marked += db
            .mark_chapters_read_matching_numbers(source, &read_ids, sibling)
            .await?;
    }

    Ok(marked)
}

/// The chapter ids of `manga_id` that are currently marked read.
async fn read_chapter_ids_of(db: &Database, manga_id: &MangaId) -> Result<Vec<ChapterId>> {
    let states = db.find_chapter_states_for_manga(manga_id).await?;

    Ok(states
        .into_iter()
        .filter(|(_, state)| state.read)
        .map(|(chapter_id, _)| ChapterId::new(manga_id.clone(), chapter_id))
        .collect())
}

#[cfg(test)]
mod tests;

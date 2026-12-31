use anyhow::Result;

use crate::{
    chapter_storage::ChapterStorage,
    database::Database,
    model::{
        Chapter, ChapterId, MangaId, TrackingBinding, TrackingProgressSnapshot, TrackingService,
        TrackingStatus, TrackingSyncDirection, TrackingSyncResult,
    },
    settings::Settings,
    tracking,
};

pub async fn sync_manga_tracking(
    db: &Database,
    chapter_storage: &ChapterStorage,
    settings: &mut Settings,
    manga_id: &MangaId,
    service: Option<TrackingService>,
    direction: TrackingSyncDirection,
) -> Result<Vec<TrackingSyncResult>> {
    let bindings = filter_bindings(db.list_tracking_bindings(manga_id).await?, service);
    let mut results = Vec::with_capacity(bindings.len());

    if matches!(direction, TrackingSyncDirection::Push) {
        let local_snapshot = db.get_local_tracking_progress(manga_id).await?;

        for binding in bindings {
            let result =
                push_binding(db, settings, manga_id, &binding, local_snapshot.clone()).await;

            match result {
                Ok((local_snapshot, remote)) => results.push(sync_result(
                    binding.service,
                    direction,
                    local_snapshot.chapter_progress,
                    remote.chapter_progress,
                )),
                Err(e) => results.push(sync_failure(binding.service, direction, &e)),
            }
        }

        return Ok(results);
    }

    let chapters = db
        .find_cached_chapters(manga_id, chapter_storage, true)
        .await?;
    for binding in bindings {
        let result = (async {
            let remote = tracking::fetch_remote_progress(settings, &binding).await?;
            apply_remote_progress(db, manga_id, &chapters, &remote).await?;
            write_sync_state(db, manga_id, binding.service, &remote).await?;
            Ok::<_, anyhow::Error>(remote)
        })
        .await;

        match result {
            Ok(remote) => results.push(sync_result(
                binding.service,
                direction,
                remote.chapter_progress,
                remote.chapter_progress,
            )),
            Err(e) => results.push(sync_failure(binding.service, direction, &e)),
        }
    }

    Ok(results)
}

pub async fn sync_manga_tracking_push(
    db: &Database,
    settings: &mut Settings,
    manga_id: &MangaId,
) -> Result<Vec<TrackingSyncResult>> {
    let bindings = db.list_tracking_bindings(manga_id).await?;
    if bindings.is_empty() {
        return Ok(Vec::new());
    }

    let local_snapshot = db.get_local_tracking_progress(manga_id).await?;
    let mut results = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let (local_snapshot, remote) =
            push_binding(db, settings, manga_id, &binding, local_snapshot.clone()).await?;

        results.push(sync_result(
            binding.service,
            TrackingSyncDirection::Push,
            local_snapshot.chapter_progress,
            remote.chapter_progress,
        ));
    }

    Ok(results)
}

async fn push_binding(
    db: &Database,
    settings: &mut Settings,
    manga_id: &MangaId,
    binding: &TrackingBinding,
    local_snapshot: TrackingProgressSnapshot,
) -> Result<(TrackingProgressSnapshot, TrackingProgressSnapshot)> {
    let local_snapshot = derive_remote_snapshot(local_snapshot, binding.total_chapters)?;
    // Carry dates from the binding so push doesn't overwrite them with null.
    let local_snapshot = TrackingProgressSnapshot {
        started_at: binding.started_at.or(local_snapshot.started_at),
        completed_at: binding.completed_at.or(local_snapshot.completed_at),
        ..local_snapshot
    };
    let remote = tracking::push_progress(settings, binding, &local_snapshot).await?;
    write_sync_state(db, manga_id, binding.service, &remote).await?;
    Ok((local_snapshot, remote))
}

async fn write_sync_state(
    db: &Database,
    manga_id: &MangaId,
    service: TrackingService,
    snapshot: &TrackingProgressSnapshot,
) -> Result<()> {
    db.set_tracking_sync_state(
        manga_id,
        service,
        snapshot.chapter_progress,
        snapshot.updated_at,
        snapshot.started_at,
        snapshot.completed_at,
    )
    .await
}

fn sync_result(
    service: TrackingService,
    direction: TrackingSyncDirection,
    local_progress: Option<i64>,
    remote_progress: Option<i64>,
) -> TrackingSyncResult {
    let message = match direction {
        TrackingSyncDirection::Push => format!("Pushed progress to {}", service.display_name()),
        TrackingSyncDirection::Pull => format!("Pulled progress from {}", service.display_name()),
    };
    TrackingSyncResult {
        service,
        direction,
        local_progress,
        remote_progress,
        message,
    }
}

fn sync_failure(
    service: TrackingService,
    direction: TrackingSyncDirection,
    error: &anyhow::Error,
) -> TrackingSyncResult {
    let message = match direction {
        TrackingSyncDirection::Push => {
            format!("Failed to push to {}: {error}", service.display_name())
        }
        TrackingSyncDirection::Pull => {
            format!("Failed to pull from {}: {error}", service.display_name())
        }
    };
    TrackingSyncResult {
        service,
        direction,
        local_progress: None,
        remote_progress: None,
        message,
    }
}

/// Pulls the tracker's progress after a link, then pushes the local one when it
/// is ahead, so chapters read before linking are not lost. Never lowers the
/// tracker's count.
pub async fn sync_manga_tracking_after_link(
    db: &Database,
    chapters: Vec<Chapter>,
    settings: &mut Settings,
    manga_id: &MangaId,
    service: TrackingService,
) -> Result<Vec<TrackingSyncResult>> {
    let Some(binding) = filter_bindings(db.list_tracking_bindings(manga_id).await?, Some(service))
        .into_iter()
        .next()
    else {
        return Ok(Vec::new());
    };

    let remote = tracking::fetch_remote_progress(settings, &binding).await?;
    // Read local progress before the pull rewrites it, or a history that is
    // ahead can become invisible.
    let local = db.get_local_tracking_progress(manga_id).await?;
    apply_remote_progress(db, manga_id, &chapters, &remote).await?;

    // Re-read before pushing: the pull may predate a tracker update and would
    // overwrite it.
    let remote = if local_is_ahead(local.chapter_progress, remote.chapter_progress) {
        tracking::fetch_remote_progress(settings, &binding).await?
    } else {
        remote
    };

    write_sync_state(db, manga_id, service, &remote).await?;

    if local_is_ahead(local.chapter_progress, remote.chapter_progress) {
        // Built by hand: the generic push path cannot see the remote's volume
        // count or a non-Planning status.
        let status = derive_link_push_status(
            local.chapter_progress,
            remote.status,
            binding.total_chapters,
        );
        let mut push_snapshot = TrackingProgressSnapshot {
            status,
            chapter_progress: local.chapter_progress,
            // Carry the remote volume count; local progress has no volume data.
            volume_progress: remote.volume_progress,
            updated_at: remote.updated_at,
            started_at: binding.started_at.or(remote.started_at),
            completed_at: binding.completed_at.or(remote.completed_at),
        };
        // Only date a completion this push causes; a remote one keeps its date.
        if matches!(push_snapshot.status, Some(TrackingStatus::Completed))
            && push_snapshot.completed_at.is_none()
            && !matches!(remote.status, Some(TrackingStatus::Completed))
        {
            push_snapshot.completed_at = Some(chrono::Utc::now().timestamp());
        }
        let returned = tracking::push_progress(settings, &binding, &push_snapshot).await?;
        write_sync_state(db, manga_id, service, &returned).await?;
        return Ok(vec![sync_result(
            service,
            TrackingSyncDirection::Push,
            push_snapshot.chapter_progress,
            returned.chapter_progress,
        )]);
    }

    Ok(vec![sync_result(
        service,
        TrackingSyncDirection::Pull,
        remote.chapter_progress,
        remote.chapter_progress,
    )])
}

/// Returns true when the local chapter progress is strictly ahead of the remote one.
fn local_is_ahead(local: Option<i64>, remote: Option<i64>) -> bool {
    local.unwrap_or(0) > remote.unwrap_or(0)
}

/// Derives the reading status to use when pushing local progress to a tracker
/// after linking, preserving the remote status in most cases.
///
/// When `local_chapters` has reached `total_chapters` the status is promoted to
/// `Completed`.  A remote status of `Planning` (or no status) becomes `Current`
/// because reading has now started.  All other statuses — `Paused`, `Dropped`,
/// `Repeating`, `Current`, `Completed` — are preserved as-is.
fn derive_link_push_status(
    local_chapters: Option<i64>,
    remote_status: Option<TrackingStatus>,
    total_chapters: Option<i64>,
) -> Option<TrackingStatus> {
    let local = local_chapters.unwrap_or(0);

    if let Some(total) = total_chapters {
        if total > 0 && local >= total {
            return Some(TrackingStatus::Completed);
        }
    }

    match remote_status {
        Some(TrackingStatus::Planning) | None => Some(TrackingStatus::Current),
        other => other,
    }
}

fn filter_bindings(
    bindings: Vec<crate::model::TrackingBinding>,
    service: Option<TrackingService>,
) -> Vec<crate::model::TrackingBinding> {
    bindings
        .into_iter()
        .filter(|binding| {
            service
                .map(|value| value == binding.service)
                .unwrap_or(true)
        })
        .collect()
}

fn derive_remote_snapshot(
    snapshot: TrackingProgressSnapshot,
    total_chapters: Option<i64>,
) -> Result<TrackingProgressSnapshot> {
    let snapshot = tracking::sanitize_progress(&snapshot)?;
    let status = match (
        snapshot.chapter_progress.unwrap_or_default(),
        total_chapters,
    ) {
        (progress, Some(total)) if total > 0 && progress >= total => {
            Some(TrackingStatus::Completed)
        }
        (progress, _) if progress > 0 => Some(TrackingStatus::Current),
        _ => snapshot.status.or(Some(TrackingStatus::Current)),
    };

    let mut result = TrackingProgressSnapshot { status, ..snapshot };

    // Auto-set completed_at when status is derived to Completed but not yet set.
    if matches!(result.status, Some(TrackingStatus::Completed)) && result.completed_at.is_none() {
        result.completed_at = Some(chrono::Utc::now().timestamp());
    }

    Ok(result)
}

async fn apply_remote_progress(
    db: &Database,
    manga_id: &MangaId,
    chapters: &[crate::model::Chapter],
    remote: &TrackingProgressSnapshot,
) -> Result<()> {
    let ids = chapter_ids_from_remote_progress(chapters, remote);
    if ids.is_empty() {
        return Ok(());
    }

    db.set_chapters_read_state(manga_id, &ids, true).await?;
    Ok(())
}

fn chapter_ids_from_remote_progress(
    chapters: &[crate::model::Chapter],
    remote: &TrackingProgressSnapshot,
) -> Vec<ChapterId> {
    if matches!(remote.status, Some(TrackingStatus::Completed)) {
        return chapters
            .iter()
            .map(|chapter| chapter.information.id.clone())
            .collect();
    }

    let progress = match remote.chapter_progress {
        Some(progress) if progress > 0 => progress as f32,
        _ => return Vec::new(),
    };

    let numeric_matches: Vec<_> = chapters
        .iter()
        .filter(|chapter| {
            chapter
                .information
                .chapter_number
                .map(|number| number <= progress)
                .unwrap_or(false)
        })
        .map(|chapter| chapter.information.id.clone())
        .collect();

    if !numeric_matches.is_empty() {
        return numeric_matches;
    }

    chapters
        .iter()
        .take(progress as usize)
        .map(|chapter| chapter.information.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_is_ahead_only_when_strictly_greater() {
        assert!(local_is_ahead(Some(41), Some(0)));
        assert!(local_is_ahead(Some(41), None));
        assert!(!local_is_ahead(Some(41), Some(41)));
        assert!(!local_is_ahead(Some(10), Some(41)));
        assert!(!local_is_ahead(None, None));
        assert!(!local_is_ahead(None, Some(3)));
    }

    use crate::model::{ChapterInformation, ChapterState, MangaId, SourceId};

    fn make_test_chapters(count: usize) -> Vec<crate::model::Chapter> {
        let manga_id = MangaId::new(SourceId::new("src".into()), "m-1".into());
        (1..=count)
            .map(|i| crate::model::Chapter {
                information: ChapterInformation {
                    id: ChapterId::new(manga_id.clone(), format!("ch-{i}")),
                    title: Some(format!("Chapter {i}")),
                    scanlator: None,
                    chapter_number: Some(i as f32),
                    volume_number: None,
                    last_updated: None,
                    thumbnail: None,
                    lang: None,
                    url: None,
                    locked: None,
                },
                state: ChapterState::default(),
                downloaded: false,
                on_tmpfs: false,
            })
            .collect()
    }

    #[test]
    fn filter_bindings_by_service() {
        use crate::model::{TrackingBinding, TrackingService};

        let bindings = vec![
            TrackingBinding {
                service: TrackingService::Anilist,
                remote_media_id: 1,
                remote_title: "Manga A".into(),
                remote_url: None,
                total_chapters: None,
                total_volumes: None,
                last_synced_progress: None,
                last_synced_at: None,
                started_at: None,
                completed_at: None,
            },
            TrackingBinding {
                service: TrackingService::MyAnimeList,
                remote_media_id: 2,
                remote_title: "Manga B".into(),
                remote_url: None,
                total_chapters: None,
                total_volumes: None,
                last_synced_progress: None,
                last_synced_at: None,
                started_at: None,
                completed_at: None,
            },
        ];

        let filtered = filter_bindings(bindings.clone(), Some(TrackingService::Anilist));
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].service, TrackingService::Anilist);

        let all = filter_bindings(bindings, None);
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn derive_remote_snapshot_completed_when_all_read() {
        let snapshot = TrackingProgressSnapshot {
            status: Some(TrackingStatus::Current),
            chapter_progress: Some(10),
            volume_progress: None,
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        let derived = derive_remote_snapshot(snapshot, Some(10)).unwrap();
        assert_eq!(derived.status, Some(TrackingStatus::Completed));
    }

    #[test]
    fn derive_remote_snapshot_current_when_partial() {
        let snapshot = TrackingProgressSnapshot {
            status: Some(TrackingStatus::Planning),
            chapter_progress: Some(5),
            volume_progress: None,
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        let derived = derive_remote_snapshot(snapshot, Some(10)).unwrap();
        assert_eq!(derived.status, Some(TrackingStatus::Current));
    }

    #[test]
    fn derive_remote_snapshot_preserves_status_when_zero_progress() {
        let snapshot = TrackingProgressSnapshot {
            status: Some(TrackingStatus::Planning),
            chapter_progress: Some(0),
            volume_progress: None,
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        let derived = derive_remote_snapshot(snapshot, Some(10)).unwrap();
        assert_eq!(derived.status, Some(TrackingStatus::Planning));
    }

    #[test]
    fn chapter_ids_completed_returns_all() {
        let chapters = make_test_chapters(5);
        let remote = TrackingProgressSnapshot {
            status: Some(TrackingStatus::Completed),
            chapter_progress: None,
            volume_progress: None,
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        let ids = chapter_ids_from_remote_progress(&chapters, &remote);
        assert_eq!(ids.len(), 5);
    }

    #[test]
    fn chapter_ids_partial_progress_by_number() {
        let chapters = make_test_chapters(10);
        let remote = TrackingProgressSnapshot {
            status: Some(TrackingStatus::Current),
            chapter_progress: Some(3),
            volume_progress: None,
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        let ids = chapter_ids_from_remote_progress(&chapters, &remote);
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn chapter_ids_zero_progress_returns_empty() {
        let chapters = make_test_chapters(5);
        let remote = TrackingProgressSnapshot {
            status: Some(TrackingStatus::Planning),
            chapter_progress: Some(0),
            volume_progress: None,
            updated_at: None,
            started_at: None,
            completed_at: None,
        };
        let ids = chapter_ids_from_remote_progress(&chapters, &remote);
        assert!(ids.is_empty());
    }

    #[test]
    fn derive_link_push_status_paused_preserved() {
        assert_eq!(
            derive_link_push_status(Some(5), Some(TrackingStatus::Paused), Some(10)),
            Some(TrackingStatus::Paused),
        );
    }

    #[test]
    fn derive_link_push_status_dropped_preserved() {
        assert_eq!(
            derive_link_push_status(Some(5), Some(TrackingStatus::Dropped), Some(10)),
            Some(TrackingStatus::Dropped),
        );
    }

    #[test]
    fn derive_link_push_status_planning_becomes_current() {
        assert_eq!(
            derive_link_push_status(Some(5), Some(TrackingStatus::Planning), Some(10)),
            Some(TrackingStatus::Current),
        );
    }

    #[test]
    fn derive_link_push_status_none_becomes_current() {
        assert_eq!(
            derive_link_push_status(Some(5), None, None),
            Some(TrackingStatus::Current),
        );
    }

    #[test]
    fn derive_link_push_status_completed_when_reaching_total() {
        assert_eq!(
            derive_link_push_status(Some(10), Some(TrackingStatus::Current), Some(10)),
            Some(TrackingStatus::Completed),
        );
    }

    #[test]
    fn derive_link_push_status_completed_remote_preserved_without_total() {
        // Already Completed remotely, and we have no known total: keep Completed.
        assert_eq!(
            derive_link_push_status(Some(10), Some(TrackingStatus::Completed), None),
            Some(TrackingStatus::Completed),
        );
    }
}

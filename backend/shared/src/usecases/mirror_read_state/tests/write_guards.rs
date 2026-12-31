use super::*;

#[tokio::test]
async fn does_nothing_when_the_origin_is_not_in_the_library() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[5.0]).await;

    mark_read(&db, &chikari, 5.0).await;
    db.remove_manga_from_library(chikari.clone()).await.unwrap();

    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(marked, 0);
    assert!(
        !is_read(&db, &buddy, "ch-5").await,
        "a cached entry the user does not follow must not seed a sync"
    );
}

#[tokio::test]
async fn the_write_rechecks_library_membership() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[5.0]).await;

    mark_read(&db, &chikari, 5.0).await;
    db.remove_manga_from_library(buddy.clone()).await.unwrap();

    let marked = db
        .mark_chapters_read_matching_numbers(&chikari, &[chapter_of(&chikari, 5.0)], &buddy)
        .await
        .unwrap();

    assert_eq!(marked, 0);
    assert!(!is_read(&db, &buddy, "ch-5").await);
}

#[tokio::test]
async fn the_write_rechecks_the_title() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[5.0]).await;

    mark_read(&db, &chikari, 5.0).await;
    db.upsert_cached_manga_information(&[crate::model::MangaInformation {
        id: buddy.clone(),
        title: Some("Love Letter From the Future".to_owned()),
        author: None,
        artist: None,
        cover_url: None,
        viewer: Default::default(),
    }])
    .await
    .unwrap();

    let marked = db
        .mark_chapters_read_matching_numbers(&chikari, &[chapter_of(&chikari, 5.0)], &buddy)
        .await
        .unwrap();

    assert_eq!(marked, 0);
    assert!(
        !is_read(&db, &buddy, "ch-5").await,
        "a title change between the lookup and the write must stop the write"
    );
}

#[tokio::test]
async fn the_write_requires_the_source_chapter_to_still_be_read() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[5.0]).await;

    // The state row exists and is explicitly unread, as marking a chapter
    // unread leaves it: the write must look at the flag, not just at the
    // row's existence.
    db.upsert_chapter_state(
        &chapter_of(&chikari, 5.0),
        crate::model::ChapterState {
            read: false,
            last_read: None,
        },
    )
    .await
    .unwrap();

    let marked = db
        .mark_chapters_read_matching_numbers(&chikari, &[chapter_of(&chikari, 5.0)], &buddy)
        .await
        .unwrap();

    assert_eq!(marked, 0);
    assert!(!is_read(&db, &buddy, "ch-5").await);
}

#[tokio::test]
async fn ignores_a_same_title_entry_from_the_same_source() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let same_source = seed(&db, "chikari", "b", "Love Letter", &[5.0]).await;

    mark_read(&db, &chikari, 5.0).await;
    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert!(
        !is_read(&db, &same_source, "ch-5").await,
        "the sync only pairs entries from different sources"
    );
}

#[tokio::test]
async fn recomputes_the_triggered_status_even_when_no_row_changes() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0]).await;

    mark_read(&db, &chikari, 1.0).await;
    mark_read(&db, &buddy, 1.0).await;
    db.set_manga_status(chikari.source_id().value(), chikari.value(), 1)
        .await
        .unwrap();

    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(marked, 0, "both entries already had the chapter read");
    assert_eq!(
        db.find_manga_status_id(&chikari).await.unwrap(),
        Some(2),
        "a retry with nothing new to mark still repairs the entry's status"
    );
}

#[tokio::test]
async fn pairs_across_sources_even_when_a_same_source_entry_shares_the_title() {
    let (_dir, db) = db().await;
    let a = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0]).await;
    let c = seed(&db, "chikari", "c", "Love Letter", &[1.0, 2.0]).await;
    let b = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0]).await;

    mark_read(&db, &b, 2.0).await;
    sync_read_state_with_same_title(&db, &a).await.unwrap();

    assert!(is_read(&db, &a, "ch-2").await);
    assert!(
        is_read(&db, &c, "ch-2").await,
        "a same-source entry still pairs with the other source's entry"
    );
}

#[tokio::test]
async fn recomputes_the_triggered_status_even_without_a_same_title_entry() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0]).await;

    mark_read(&db, &chikari, 1.0).await;
    db.set_manga_status(chikari.source_id().value(), chikari.value(), 1)
        .await
        .unwrap();

    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(marked, 0, "no sibling exists to mark");
    assert_eq!(
        db.find_manga_status_id(&chikari).await.unwrap(),
        Some(2),
        "the entry's status is repaired even when there is nobody to sync with"
    );
}

#[tokio::test]
async fn ignores_empty_titles() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "", &[5.0]).await;

    mark_read(&db, &chikari, 5.0).await;
    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert!(
        !is_read(&db, &buddy, "ch-5").await,
        "two empty titles are not the same work"
    );
}

#[tokio::test]
async fn converges_regardless_of_sibling_order() {
    let (_dir, db) = db().await;
    // The relay entry's source sorts before the origin's source, so one
    // pass sees the origin's same-source sibling before the relay has
    // brought it the missing chapter.
    // Seeded in this order so the sibling list comes back with the relay
    // first: a single pass then visits `a` before `b` has given it ch-1.
    let b = seed(&db, "aaa-source", "b", "Love Letter", &[1.0, 2.0]).await;
    let a = seed(&db, "zzz-source", "a", "Love Letter", &[1.0, 2.0]).await;
    let c = seed(&db, "zzz-source", "c", "Love Letter", &[1.0, 2.0]).await;

    mark_read(&db, &a, 1.0).await;
    mark_read(&db, &b, 2.0).await;

    sync_read_state_with_same_title(&db, &c).await.unwrap();

    assert!(
        is_read(&db, &c, "ch-1").await && is_read(&db, &c, "ch-2").await,
        "the group must reach the union no matter which order the siblings come back in"
    );
}

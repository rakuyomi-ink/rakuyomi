use super::*;
use tempfile::tempdir;

mod write_guards;

async fn seed(db: &Database, source: &str, manga: &str, title: &str, numbers: &[f64]) -> MangaId {
    let manga_id = MangaId::from_strings(source.to_owned(), manga.to_owned());

    db.upsert_cached_manga_information(&[crate::model::MangaInformation {
        id: manga_id.clone(),
        title: Some(title.to_owned()),
        author: None,
        artist: None,
        cover_url: None,
        viewer: Default::default(),
    }])
    .await
    .unwrap();

    let chapters: Vec<_> = numbers
        .iter()
        .map(|number| crate::model::ChapterInformation {
            id: ChapterId::new(manga_id.clone(), format!("ch-{number}")),
            title: Some(format!("Chapter {number}")),
            scanlator: None,
            chapter_number: Some(*number as f32),
            volume_number: None,
            last_updated: None,
            thumbnail: None,
            lang: None,
            url: None,
            locked: None,
        })
        .collect();

    db.upsert_cached_chapter_informations(&manga_id, &chapters)
        .await
        .unwrap();
    db.add_manga_to_library(manga_id.clone()).await.unwrap();

    manga_id
}

async fn is_read(db: &Database, manga_id: &MangaId, chapter: &str) -> bool {
    let id = ChapterId::new(manga_id.clone(), chapter.to_owned());
    let state = db.find_chapter_state(&id).await.unwrap();

    matches!(state, Some(state) if state.read)
}

fn chapter_of(manga_id: &MangaId, number: f64) -> ChapterId {
    ChapterId::new(manga_id.clone(), format!("ch-{number}"))
}

async fn mark_read(db: &Database, manga_id: &MangaId, number: f64) {
    db.mark_chapter_as_read(&chapter_of(manga_id, number), Some(true))
        .await
        .unwrap();
}

async fn db() -> (tempfile::TempDir, Database) {
    let dir = tempdir().unwrap();
    let db = Database::new(&dir.path().join("test.db")).await.unwrap();

    (dir, db)
}

#[tokio::test]
async fn marks_the_same_number_read_on_a_same_title_entry() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0, 5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0, 5.0]).await;

    mark_read(&db, &chikari, 5.0).await;
    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert!(
        is_read(&db, &buddy, "ch-5").await,
        "chapter 5 must be read on the sibling"
    );
    assert!(
        !is_read(&db, &buddy, "ch-1").await,
        "only the marked chapter may change"
    );
}

#[tokio::test]
async fn skips_a_number_the_sibling_does_not_have() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0]).await;

    mark_read(&db, &chikari, 5.0).await;
    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(marked, 0, "nothing exists to mark on the sibling");
    assert!(!is_read(&db, &buddy, "ch-1").await);
}

#[tokio::test]
async fn ignores_a_different_title() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let other = seed(
        &db,
        "novelbuddy",
        "b",
        "Love Letter From the Future",
        &[5.0],
    )
    .await;

    mark_read(&db, &chikari, 5.0).await;
    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert!(
        !is_read(&db, &other, "ch-5").await,
        "titles must match exactly, not approximately"
    );
}

#[tokio::test]
async fn ignores_case_differences() {
    let (_dir, db) = db().await;
    let a = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let b = seed(&db, "novelbuddy", "b", "love letter", &[5.0]).await;

    mark_read(&db, &a, 5.0).await;
    sync_read_state_with_same_title(&db, &a).await.unwrap();

    assert!(
        !is_read(&db, &b, "ch-5").await,
        "exact equality is the contract; case folding is not applied"
    );
}

#[tokio::test]
async fn nothing_read_marks_nothing() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[5.0]).await;

    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(marked, 0);
    assert!(!is_read(&db, &buddy, "ch-5").await);
}

#[tokio::test]
async fn leaves_an_already_read_sibling_chapter_alone() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[5.0]).await;

    // The sibling already has it read, with a timestamp of its own.
    let already = chapter_of(&buddy, 5.0);
    db.upsert_chapter_state(
        &already,
        crate::model::ChapterState {
            read: true,
            last_read: Some(1_000),
        },
    )
    .await
    .unwrap();

    mark_read(&db, &chikari, 5.0).await;
    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(marked, 0, "an already-read chapter must not be rewritten");

    let state = db.find_chapter_state(&already).await.unwrap().unwrap();
    assert_eq!(
        state.last_read,
        Some(1_000),
        "the sibling's own timestamp must survive the sync"
    );
}

#[tokio::test]
async fn ignores_entries_outside_the_library() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[5.0]).await;

    db.remove_manga_from_library(buddy.clone()).await.unwrap();

    mark_read(&db, &chikari, 5.0).await;
    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert!(
        !is_read(&db, &buddy, "ch-5").await,
        "a search result the user never followed must not be touched"
    );
}

#[tokio::test]
async fn does_not_move_the_siblings_reading_status() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0]).await;

    assert_eq!(
        db.find_manga_status_id(&buddy).await.unwrap(),
        Some(1),
        "a fresh library entry starts unread"
    );

    mark_read(&db, &chikari, 1.0).await;
    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(
        db.find_manga_status_id(&buddy).await.unwrap(),
        Some(1),
        "syncing must not move the other entry's reading status"
    );
}

#[tokio::test]
async fn does_not_match_a_chapter_that_was_renumbered_after_the_lookup() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[5.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[5.0]).await;

    // A source refresh renumbers the origin's chapter. The id stays, the
    // number does not, so the number it used to carry is no longer eligible.
    db.upsert_cached_chapter_informations(
        &chikari,
        &[crate::model::ChapterInformation {
            id: ChapterId::new(chikari.clone(), "ch-5".to_owned()),
            title: Some("Chapter 5".to_owned()),
            scanlator: None,
            chapter_number: Some(6.0),
            volume_number: None,
            last_updated: None,
            thumbnail: None,
            lang: None,
            url: None,
            locked: None,
        }],
    )
    .await
    .unwrap();

    mark_read(&db, &chikari, 5.0).await;
    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert!(
        !is_read(&db, &buddy, "ch-5").await,
        "eligibility is decided from the numbers the origin has now, not the ones it had"
    );
}

#[tokio::test]
async fn returns_only_the_chapters_it_actually_marked() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0]).await;

    let already = chapter_of(&buddy, 1.0);
    db.upsert_chapter_state(
        &already,
        crate::model::ChapterState {
            read: true,
            last_read: None,
        },
    )
    .await
    .unwrap();

    mark_read(&db, &chikari, 1.0).await;
    mark_read(&db, &chikari, 2.0).await;
    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(
        marked, 1,
        "only the newly marked row is counted, not the already-read one"
    );
}

#[tokio::test]
async fn syncs_both_directions_with_the_same_title() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0, 3.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0, 3.0]).await;

    // Each entry knows a chapter the other does not.
    mark_read(&db, &chikari, 2.0).await;
    mark_read(&db, &buddy, 1.0).await;

    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert!(
        is_read(&db, &buddy, "ch-2").await,
        "what the triggered entry has read reaches the sibling"
    );
    assert!(
        is_read(&db, &chikari, "ch-1").await,
        "what the sibling has read reaches the triggered entry"
    );
    assert!(!is_read(&db, &chikari, "ch-3").await);
    assert!(!is_read(&db, &buddy, "ch-3").await);
}

#[tokio::test]
async fn syncs_through_a_sibling_added_with_its_own_progress() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0]).await;

    mark_read(&db, &buddy, 2.0).await;
    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(marked, 1, "only the newly marked row is counted");
    assert!(is_read(&db, &chikari, "ch-2").await);
}

#[tokio::test]
async fn syncing_without_a_same_title_entry_does_nothing() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0]).await;
    seed(&db, "novelbuddy", "b", "Other Title", &[1.0]).await;

    mark_read(&db, &chikari, 1.0).await;
    let marked = sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(marked, 0);
}

#[tokio::test]
async fn advances_the_triggered_entry_status_after_syncing() {
    let (_dir, db) = db().await;
    let chikari = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0]).await;
    let buddy = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0]).await;

    mark_read(&db, &chikari, 1.0).await;
    mark_read(&db, &buddy, 2.0).await;
    assert_eq!(
        db.find_manga_status_id(&chikari).await.unwrap(),
        Some(2),
        "one of two read puts the entry in Reading"
    );

    sync_read_state_with_same_title(&db, &chikari)
        .await
        .unwrap();

    assert_eq!(
        db.find_manga_status_id(&chikari).await.unwrap(),
        Some(3),
        "all chapters read with no publishing status advances to status 3 (On Hold)"
    );
}

#[tokio::test]
async fn unions_progress_across_three_same_title_entries() {
    let (_dir, db) = db().await;
    let a = seed(&db, "chikari", "a", "Love Letter", &[1.0, 2.0, 3.0]).await;
    let b = seed(&db, "novelbuddy", "b", "Love Letter", &[1.0, 2.0, 3.0]).await;
    let c = seed(&db, "othersource", "c", "Love Letter", &[1.0, 2.0, 3.0]).await;

    mark_read(&db, &a, 1.0).await;
    mark_read(&db, &b, 2.0).await;
    mark_read(&db, &c, 3.0).await;

    sync_read_state_with_same_title(&db, &a).await.unwrap();

    for entry in [&a, &b, &c] {
        for chapter in ["ch-1", "ch-2", "ch-3"] {
            assert!(
                is_read(&db, entry, chapter).await,
                "{chapter} must be read on every entry in the group"
            );
        }
    }
}

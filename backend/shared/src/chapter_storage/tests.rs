use super::index::read_directory_file_names;
use super::*;
use crate::model::MangaId;
use size::Size;
use std::io::Write as _;
use tempfile::tempdir;

#[test]
fn orphan_sweep_removes_only_tempfile_generated_regular_files() {
    let dir = tempdir().unwrap();
    let orphan = dir.path().join(".tmpAb3dE9");
    let backup_file = dir.path().join(".tmp-backup.cbz");
    let backup_dir = dir.path().join(".tmp-backup");
    let short_prefix = dir.path().join(".tmp");
    let chapter = dir.path().join("Zm9vYmFy.cbz");
    let generated_looking_dir = dir.path().join(".tmpZz9Yx0");

    fs::write(&orphan, b"partial").unwrap();
    fs::write(&backup_file, b"keep").unwrap();
    fs::create_dir(&backup_dir).unwrap();
    fs::write(&short_prefix, b"keep").unwrap();
    fs::write(&chapter, b"keep").unwrap();
    fs::create_dir(&generated_looking_dir).unwrap();

    ChapterStorage::cleanup_orphan_temp_files(dir.path()).unwrap();

    assert!(
        !orphan.exists(),
        "orphan temporary download should be removed"
    );
    assert!(backup_file.exists(), "non-generated names must be kept");
    assert!(backup_dir.exists(), "directories must be kept");
    assert!(short_prefix.exists(), "bare prefix must be kept");
    assert!(chapter.exists(), "persisted chapters must be kept");
    assert!(
        generated_looking_dir.exists(),
        "directories must be kept even when the name matches"
    );
}

#[test]
fn poster_temp_files_are_swept_on_startup() {
    let dir = tempdir().unwrap();
    let poster_dir = dir.path().join(".posters");
    fs::create_dir_all(&poster_dir).unwrap();
    let orphan = poster_dir.join(".tmpAb3dE9");
    fs::write(&orphan, b"partial").unwrap();

    let _storage = ChapterStorage::new(dir.keep(), Size::from_mebibytes(100.0), false).unwrap();

    assert!(!orphan.exists());
}

fn make_storage() -> ChapterStorage {
    let dir = tempdir().unwrap();
    ChapterStorage::new(dir.keep(), Size::from_mebibytes(100.0), false).unwrap()
}

fn make_rgb_jpeg(width: u32, height: u32) -> Vec<u8> {
    let pixels: Vec<u8> = vec![128u8; (width * height * 3) as usize];
    let mut comp = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_RGB);
    comp.set_size(width as usize, height as usize);
    comp.set_fastest_defaults();
    let mut comp = comp.start_compress(Vec::new()).unwrap();
    comp.write_scanlines(&pixels).unwrap();
    comp.finish().unwrap()
}

fn output_dimensions(jpeg: &[u8]) -> (u32, u32) {
    let cursor = std::io::Cursor::new(jpeg);
    let img = image::ImageReader::new(cursor)
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap();
    (img.width(), img.height())
}

#[test]
fn clones_share_an_updated_size_limit() {
    let dir = tempdir().unwrap();
    let storage =
        ChapterStorage::new(dir.path().to_path_buf(), Size::from_mebibytes(100.0), false).unwrap();
    let clone = storage.clone();
    storage.set_storage_size_limit(Size::from_mebibytes(2.0));
    assert_eq!(
        clone.size_limit().bytes(),
        Size::from_mebibytes(2.0).bytes()
    );
}

#[tokio::test]
async fn deleting_an_errors_file_leaves_the_size_counter_alone() {
    let dir = tempdir().unwrap();
    let storage =
        ChapterStorage::new(dir.path().to_path_buf(), Size::from_mebibytes(100.0), false).unwrap();
    let chapter_id = ChapterId::from_strings(
        "source".to_string(),
        "manga".to_string(),
        "chapter".to_string(),
    );
    let staging = tempdir().unwrap();
    let temporary_file = NamedTempFile::new_in(staging.path()).unwrap();
    fs::write(temporary_file.path(), b"chapter bytes").unwrap();
    let persisted = storage
        .persist_chapter(&chapter_id, false, temporary_file, &vec![], false)
        .await
        .unwrap();
    let stored = storage.stored_size_bytes();
    let errors = storage.errors_source_path(&persisted).unwrap();
    fs::write(&errors, b"{}").unwrap();
    storage
        .delete_filename(
            errors.file_name().unwrap().to_string_lossy().into_owned(),
            false,
        )
        .await
        .unwrap();
    assert_eq!(storage.stored_size_bytes(), stored);
}

#[tokio::test]
async fn a_job_cloned_before_a_path_change_persists_into_the_new_path() {
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    let storage = ChapterStorage::new(
        first.path().to_path_buf(),
        Size::from_mebibytes(100.0),
        false,
    )
    .unwrap();

    // A download job takes a copy when it is created, then the user moves
    // the storage folder while the download is still running.
    let job_storage = storage.clone();
    let chapter_id = ChapterId::from_strings(
        "source".to_string(),
        "manga".to_string(),
        "chapter".to_string(),
    );

    let staging = tempdir().unwrap();
    let temporary_file = NamedTempFile::new_in(staging.path()).unwrap();
    fs::write(temporary_file.path(), b"chapter bytes").unwrap();

    let mut shared = storage;
    shared
        .set_downloads_folder_path(second.path().to_path_buf())
        .unwrap();

    let persisted = job_storage
        .persist_chapter(&chapter_id, false, temporary_file, &vec![], false)
        .await
        .unwrap();

    assert!(
        persisted.starts_with(second.path()),
        "a copy that outlives the change must persist into the new path, got {}",
        persisted.display()
    );
}

#[test]
fn image_is_transcoded_to_jpeg() {
    let _storage = make_storage();
    let input = make_rgb_jpeg(200, 300);
    let output = ChapterStorage::convert_image_data_to_jpeg(&input).unwrap();
    let (w, h) = output_dimensions(&output);
    assert_eq!((w, h), (200, 300));
}

#[test]
fn tall_poster_is_capped_to_thumbnail_height() {
    let input = make_rgb_jpeg(400, 1200);
    let output = ChapterStorage::convert_image_data_to_jpeg(&input).unwrap();
    let (w, h) = output_dimensions(&output);
    assert_eq!((w, h), (171, 512));
}

#[cfg(unix)]
#[tokio::test]
async fn directory_index_skips_dangling_symlinks() {
    let dir = tempdir().unwrap();
    let live_target = dir.path().join("live-target");
    fs::write(&live_target, b"x").unwrap();
    std::os::unix::fs::symlink(&live_target, dir.path().join("live")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("missing"), dir.path().join("dead")).unwrap();
    let names = read_directory_file_names(dir.path()).await.unwrap();
    assert!(names.contains("live-target") && names.contains("live"));
    assert!(!names.contains("dead"));
}

#[tokio::test]
async fn poster_index_finds_written_poster_by_id() {
    let storage = make_storage();
    let manga_id = MangaId::from_strings("source".into(), "manga".into());
    let path = storage.path_for_poster(&manga_id);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"poster").unwrap();

    let index = storage.poster_index().await;
    assert_eq!(index.path_for(&manga_id), Some(path));
    assert_eq!(
        index.path_for(&MangaId::from_strings("source".into(), "other".into())),
        None
    );
}

#[tokio::test]
async fn indexes_cache_posters_and_match_stored_precedence() {
    let root = tempdir().unwrap();
    let downloads = root.path().join("downloads");
    let mut s = ChapterStorage::new(downloads.clone(), Size::from_mebibytes(100.0), false).unwrap();
    let id = ChapterId::from_strings("source".into(), "manga".into(), "chapter".into());
    let legacy = downloads.join(ChapterStorage::legacy_chapter_file_name(&id, false));
    fs::write(&legacy, b"x").unwrap();
    let index = s.stored_chapter_index().await;
    assert_eq!(index.path_for(&id, false), Some(legacy));
    assert_eq!(index.path_for(&id, true), None);
    let new_cbz = s.get_path_to_store_chapter(&id, false, false);
    fs::write(&new_cbz, b"x").unwrap();
    let index = s.stored_chapter_index().await;
    assert_eq!(index.path_for(&id, false), Some(new_cbz));
    fs::create_dir_all(s.tmpfs_path()).unwrap();
    s.ram_enabled = true;
    let ram = s.get_path_to_store_chapter(&id, false, true);
    fs::write(&ram, b"x").unwrap();
    let index = s.stored_chapter_index().await;
    assert_eq!(index.path_for(&id, true), Some(ram));

    let manga = MangaId::from_strings("source".into(), "manga".into());
    assert!(s.poster_index().await.path_for(&manga).is_none());
    let poster = s.path_for_poster(&manga);
    fs::create_dir_all(poster.parent().unwrap()).unwrap();
    fs::write(&poster, b"x").unwrap();
    s.invalidate_poster_index();
    let cached = s.poster_index().await;
    assert_eq!(cached.path_for(&manga), Some(poster));
    assert!(Arc::ptr_eq(&cached, &s.poster_index().await));
    s.set_downloads_folder_path(root.path().join("other"))
        .unwrap();
    assert!(s.poster_index().await.path_for(&manga).is_none());
}

#[tokio::test]
async fn poster_keeps_legacy_file_name_and_directory() {
    let storage = make_storage();
    let manga_id = MangaId::from_strings("source".into(), "manga".into());
    let path = storage.path_for_poster(&manga_id);
    assert_eq!(path.parent().unwrap().file_name().unwrap(), ".posters");
    assert!(!path.exists());
}

/// The cross-device fallback is the only branch that reads the staged file,
/// so it has to cope with a cursor the writer left at the end.
#[test]
fn persist_into_copies_the_whole_file_across_filesystems() {
    // The rename only crosses a device when the two live on different
    // filesystems; skip where that is not available.
    let Some(staging) = tempdir_in_different_device() else {
        return;
    };
    let destination_dir = tempdir().unwrap();
    if stat_device(staging.path()) == stat_device(destination_dir.path()) {
        return;
    }

    let contents = b"chapter bytes that must arrive intact";
    let temporary_file = NamedTempFile::new_in(staging.path()).unwrap();
    {
        let mut writer = temporary_file.as_file();
        writer.write_all(contents).unwrap();
        // Leave the cursor at the end, as the CBZ writer does.
        writer.seek(std::io::SeekFrom::End(0)).unwrap();
    }

    let destination = destination_dir.path().join("chapter.cbz");
    ChapterStorage::persist_into(temporary_file, &destination).unwrap();

    assert_eq!(fs::read(&destination).unwrap(), contents);
}

fn tempdir_in_different_device() -> Option<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix("rakuyomi-crossdev")
        .tempdir_in("/dev/shm")
        .ok()
}

fn stat_device(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).unwrap().dev()
}

#[tokio::test]
async fn a_path_change_keeps_the_job_counter_shared() {
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    let storage = ChapterStorage::new(
        first.path().to_path_buf(),
        Size::from_mebibytes(100.0),
        false,
    )
    .unwrap();

    let job_storage = storage.clone();
    let mut shared = storage;
    shared
        .set_downloads_folder_path(second.path().to_path_buf())
        .unwrap();

    let chapter_id = ChapterId::from_strings("source".into(), "manga".into(), "chapter".into());
    let staging = tempdir().unwrap();
    let temporary_file = NamedTempFile::new_in(staging.path()).unwrap();
    fs::write(temporary_file.path(), b"12345").unwrap();

    job_storage
        .persist_chapter(&chapter_id, false, temporary_file, &vec![], false)
        .await
        .unwrap();

    assert_eq!(
        shared.stored_size_bytes(),
        5,
        "a job cloned before the change must still update the shared counter"
    );
}

/// Disabling RAM must be sticky: a later storage-path change ran the
/// remount whenever a size was still remembered, silently turning RAM back
/// on behind the user's back.
#[test]
fn changing_the_path_does_not_re_enable_disabled_ram() {
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    // Use a nested folder so the tmpfs sibling stays inside each tempdir:
    // `tmpfs_path` is the parent of the downloads folder, and pointing it at
    // the tempdir root would put the mount point in the system temp folder
    // where `disable_ram` could remove an unrelated directory.
    let mut storage = ChapterStorage::new(
        first.path().join("downloads"),
        Size::from_mebibytes(100.0),
        false,
    )
    .unwrap();

    // RAM was on once and the user turned it off; the remembered size is
    // what a later path change must not act on.
    storage.ram_enabled = true;
    storage.ram_size_mb = Some(64);
    storage.disable_ram();
    assert!(!storage.is_ram_enabled());

    storage
        .set_downloads_folder_path(second.path().join("downloads"))
        .unwrap();

    assert!(
        !storage.is_ram_enabled(),
        "a path change must not re-enable RAM storage"
    );
}

/// A remount that cannot complete must not publish the new path: callers
/// treat an error here as "nothing changed".
///
/// Linux only: elsewhere `remount_tmpfs_if_moved` is a no-op, so no error is
/// raised and there is nothing to assert.
#[cfg(target_os = "linux")]
#[test]
fn a_failed_remount_leaves_the_downloads_path_untouched() {
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    let mut storage = ChapterStorage::new(
        first.path().to_path_buf(),
        Size::from_mebibytes(100.0),
        false,
    )
    .unwrap();

    // Pretend RAM storage is on, and make its mount point impossible to
    // create by occupying the name with a regular file.
    storage.ram_enabled = true;
    storage.ram_size_mb = Some(64);
    fs::write(second.path().join("tmpfs"), b"not a directory").unwrap();

    let before = storage.downloads_path();
    let result = storage.set_downloads_folder_path(second.path().join("downloads"));

    assert!(result.is_err(), "the remount must fail here");
    assert_eq!(
        storage.downloads_path(),
        before,
        "a failed remount must not move the storage path"
    );
    // The path must be left alone; that is the contract callers rely on. RAM
    // is dropped on the way - `remount_tmpfs_if_moved` unmounts the location
    // it is leaving before mounting the new one, so a failure part-way
    // through leaves the storage without RAM rather than on a half-moved
    // path. Losing RAM is recoverable; an unsaved directory is not.
    assert!(
        !storage.is_ram_enabled(),
        "a failed remount must leave RAM off rather than half-applied"
    );
}

/// A rollback must land on the persisted directory even when the RAM
/// remount for it cannot succeed, otherwise chapters keep going somewhere
/// the settings file does not name.
#[test]
fn restore_downloads_path_publishes_the_path_even_with_ram_enabled() {
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    let mut storage = ChapterStorage::new(
        first.path().join("downloads"),
        Size::from_mebibytes(100.0),
        false,
    )
    .unwrap();

    // Move the storage to `second` by the only path that cannot fail: a real
    // mount needs CAP_SYS_ADMIN, which the test host may lack, and
    // `set_downloads_folder_path(...).ok()` would then leave the path
    // untouched and make the assertion below vacuous.
    storage.restore_downloads_path(second.path().join("downloads"));
    assert_eq!(
        storage.downloads_path(),
        second.path().join("downloads"),
        "the fixture must actually move the storage"
    );

    // Pretend RAM is on at that location.
    storage.ram_enabled = true;
    storage.ram_size_mb = Some(64);

    storage.restore_downloads_path(first.path().join("downloads"));

    assert_eq!(storage.downloads_path(), first.path().join("downloads"));
    assert!(
        !storage.is_ram_enabled(),
        "restoring without a remount must drop RAM rather than lie about it"
    );
}

/// A rollback must not leave a tmpfs mounted for the directory it abandons:
/// `ram_enabled` is cleared, so no later call would ever unmount it.
///
/// Linux only: elsewhere `disable_ram` only clears the flags and never
/// touches the directory, so there is nothing to assert.
#[cfg(target_os = "linux")]
#[test]
fn restore_downloads_path_unmounts_the_abandoned_location() {
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    let mut storage = ChapterStorage::new(
        first.path().join("downloads"),
        Size::from_mebibytes(100.0),
        false,
    )
    .unwrap();

    // Simulate "the path was published to `second` and a tmpfs was mounted
    // there": a real mount needs CAP_SYS_ADMIN, which the test host may lack,
    // so put the runtime in that state directly and create the mount point.
    storage.restore_downloads_path(second.path().join("downloads"));
    let abandoned_mount = second.path().join("tmpfs");
    fs::create_dir_all(&abandoned_mount).unwrap();
    storage.ram_enabled = true;
    storage.ram_size_mb = Some(64);

    storage.restore_downloads_path(first.path().join("downloads"));

    assert_eq!(storage.downloads_path(), first.path().join("downloads"));
    assert!(
        !storage.is_ram_enabled(),
        "RAM must be off after a bare restore"
    );
    assert!(
        !abandoned_mount.exists(),
        "the abandoned mount point must not be left behind, got {}",
        abandoned_mount.display()
    );
}

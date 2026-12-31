use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::model::ChapterId;

use super::ChapterStorage;

/// Snapshot of the stored chapter files in persistent and optional tmpfs storage.
pub struct StoredChapterIndex {
    downloads: PathBuf,
    tmpfs: Option<PathBuf>,
    files: HashSet<PathBuf>,
    failed_dirs: Vec<PathBuf>,
}

impl StoredChapterIndex {
    fn contains(&self, path: &Path) -> bool {
        self.files.contains(path)
            || self
                .failed_dirs
                .iter()
                .any(|dir| path.starts_with(dir) && path.exists())
    }

    /// Returns the stored chapter path using the same precedence as `get_stored_chapter`.
    pub fn path_for(&self, chapter_id: &ChapterId, use_ram: bool) -> Option<PathBuf> {
        stored_chapter_candidates(&self.downloads, self.tmpfs.as_deref(), chapter_id, use_ram)
            .find(|path| self.contains(path))
    }

    pub fn path_for_ram(&self, chapter_id: &ChapterId) -> Option<PathBuf> {
        self.tmpfs.as_ref()?;
        stored_chapter_candidates(&self.downloads, self.tmpfs.as_deref(), chapter_id, true)
            .find(|path| self.contains(path))
    }
}

fn stored_chapter_candidates(
    downloads: &Path,
    tmpfs: Option<&Path>,
    chapter_id: &ChapterId,
    use_ram: bool,
) -> std::vec::IntoIter<PathBuf> {
    let Some(dir) = (if use_ram { tmpfs } else { Some(downloads) }) else {
        return Vec::new().into_iter();
    };
    let mut candidates = [false, true]
        .map(|novel| dir.join(ChapterStorage::chapter_file_name(chapter_id, novel)))
        .to_vec();
    if !use_ram {
        candidates.extend([false, true].map(|novel| {
            downloads.join(ChapterStorage::legacy_chapter_file_name(chapter_id, novel))
        }));
    }
    candidates.into_iter()
}

pub(super) async fn read_directory_file_names(dir: &Path) -> Option<HashSet<String>> {
    let mut files = HashSet::new();
    let mut entries = match tokio::fs::read_dir(dir).await {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(files),
        Err(err) => {
            log::warn!("failed to read directory index {}: {err}", dir.display());
            return None;
        }
    };
    while let Some(entry) = match entries.next_entry().await {
        Ok(entry) => entry,
        Err(err) => {
            log::warn!(
                "failed to read directory index entry in {}: {err}",
                dir.display()
            );
            return None;
        }
    } {
        if let Ok(name) = entry.file_name().into_string() {
            if tokio::fs::metadata(entry.path()).await.is_ok() {
                files.insert(name);
            }
        }
    }
    Some(files)
}

impl ChapterStorage {
    pub fn get_stored_chapter(&self, id: &ChapterId, use_ram: bool) -> Option<PathBuf> {
        let downloads = self.downloads_folder();
        let tmpfs = self.ram_enabled.then(|| self.tmpfs_path());
        stored_chapter_candidates(&downloads, tmpfs.as_deref(), id, use_ram)
            .find(|path| path.exists())
    }

    /// Scans the chapter directories once so cached listings can resolve stored
    /// chapters without per-chapter filesystem checks.
    pub async fn stored_chapter_index(&self) -> StoredChapterIndex {
        let downloads = self.downloads_folder();
        let tmpfs = self.ram_enabled.then(|| self.tmpfs_path());
        let mut files = HashSet::new();
        let mut failed_dirs = Vec::new();
        for dir in std::iter::once(&downloads).chain(tmpfs.iter()) {
            match read_directory_file_names(dir).await {
                Some(names) => files.extend(names.into_iter().map(|name| dir.join(name))),
                None => failed_dirs.push(dir.clone()),
            }
        }
        StoredChapterIndex {
            downloads,
            tmpfs,
            files,
            failed_dirs,
        }
    }
}

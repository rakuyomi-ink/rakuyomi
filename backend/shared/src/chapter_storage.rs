use std::fs;
use std::io::Seek;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use anyhow::{anyhow, Context, Result};
use log::debug;
use size::Size;
use tempfile::NamedTempFile;
use walkdir::{DirEntry, WalkDir};

use crate::model::ChapterId;

mod index;
mod paths;
mod poster;
mod tmpfs;

pub use index::StoredChapterIndex;
pub use poster::PosterIndex;

use paths::{is_tempfile_generated_name, sdr_path, tmpfs_sibling};

const CHAPTER_FILE_EXTENSION: [&str; 2] = ["cbz", "epub"];

pub struct ChapterStorage {
    /// Persistent download path. Copies share it, so an in-flight download job
    /// follows a settings change instead of finishing into the old directory.
    downloads_folder_path: Arc<RwLock<PathBuf>>,
    ram_enabled: bool,
    /// Size of the tmpfs mount, kept so a path change can remount it in the
    /// new location.
    ram_size_mb: Option<usize>,
    tmpfs_mount_error: Option<String>,
    storage_size_limit: Arc<AtomicU64>,
    cached_storage_size: Arc<AtomicU64>,
    persist_lock: Arc<tokio::sync::Mutex<()>>,
    poster_index_cache: Arc<RwLock<Option<Arc<PosterIndex>>>>,
    poster_index_generation: Arc<AtomicU64>,
}

impl Clone for ChapterStorage {
    fn clone(&self) -> Self {
        Self {
            downloads_folder_path: Arc::clone(&self.downloads_folder_path),
            ram_enabled: self.ram_enabled,
            ram_size_mb: self.ram_size_mb,
            tmpfs_mount_error: self.tmpfs_mount_error.clone(),
            storage_size_limit: Arc::clone(&self.storage_size_limit),
            cached_storage_size: Arc::clone(&self.cached_storage_size),
            persist_lock: Arc::clone(&self.persist_lock),
            poster_index_cache: Arc::clone(&self.poster_index_cache),
            poster_index_generation: Arc::clone(&self.poster_index_generation),
        }
    }
}

impl ChapterStorage {
    /// Current persistent downloads directory.
    fn downloads_folder(&self) -> PathBuf {
        // A poisoned lock means another thread panicked while writing the path,
        // not that the path is invalid, so recover the value instead of
        // propagating the panic into every download.
        self.downloads_folder_path
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn size_limit(&self) -> Size {
        Size::from_bytes(self.storage_size_limit.load(Ordering::Relaxed))
    }

    fn subtract_stored_size(&self, bytes: u64) {
        let _ =
            self.cached_storage_size
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                    Some(current.saturating_sub(bytes))
                });
    }

    pub fn set_storage_size_limit(&self, limit: Size) {
        self.storage_size_limit
            .store(limit.bytes().max(0) as u64, Ordering::Relaxed);
    }

    pub fn new(
        downloads_folder_path: PathBuf,
        storage_size_limit: Size,
        ram_enabled: bool,
    ) -> Result<Self> {
        fs::create_dir_all(&downloads_folder_path)
            .with_context(|| "while trying to ensure chapter storage exists")?;

        let mut folders = vec![
            downloads_folder_path.clone(),
            downloads_folder_path.join(".posters"),
        ];
        if let Some(tmpfs) = tmpfs_sibling(&downloads_folder_path) {
            folders.push(tmpfs);
        }
        for folder in folders {
            if let Err(err) = Self::cleanup_orphan_temp_files(&folder) {
                log::warn!(
                    "Failed to sweep orphan temporary downloads in {}: {}",
                    folder.display(),
                    err
                );
            }
        }

        let storage = Self {
            downloads_folder_path: Arc::new(RwLock::new(downloads_folder_path)),
            ram_enabled,
            ram_size_mb: None,
            tmpfs_mount_error: None,
            storage_size_limit: Arc::new(AtomicU64::new(storage_size_limit.bytes().max(0) as u64)),
            cached_storage_size: Arc::new(AtomicU64::new(0)),
            persist_lock: Arc::new(tokio::sync::Mutex::new(())),
            poster_index_cache: Arc::new(RwLock::new(None)),
            poster_index_generation: Arc::new(AtomicU64::new(0)),
        };
        storage.refresh_storage_size();

        Ok(storage)
    }

    /// Remove orphan temporary downloads left behind when a download was
    /// interrupted (e.g. backend OOM-killed). `NamedTempFile::new_in` creates
    /// regular files named `.tmp` + 6 alphanumeric characters in the downloads
    /// folder; only entries of that exact shape are swept, so anything else a
    /// user keeps there is left alone.
    fn cleanup_orphan_temp_files(downloads_folder_path: &Path) -> Result<()> {
        use log::warn;

        let entries = match fs::read_dir(downloads_folder_path) {
            Ok(entries) => entries,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err.into()),
        };

        for entry in entries {
            let entry = entry?;
            let is_regular_file = match entry.file_type() {
                Ok(file_type) => file_type.is_file(),
                Err(err) => {
                    warn!(
                        "Failed to inspect {} while sweeping orphans: {}",
                        entry.path().display(),
                        err
                    );
                    false
                }
            };
            let is_temp_name = entry
                .file_name()
                .to_str()
                .is_some_and(is_tempfile_generated_name);

            if is_regular_file && is_temp_name {
                let path = entry.path();
                if let Err(e) = fs::remove_file(&path) {
                    warn!(
                        "Failed to remove orphan temp file {}: {}",
                        path.display(),
                        e
                    );
                }
            }
        }
        Ok(())
    }

    /// Persistent downloads storage path.
    pub fn downloads_path(&self) -> PathBuf {
        self.downloads_folder()
    }

    pub fn collect_all_files(&self, depth: usize) -> std::collections::HashSet<PathBuf> {
        WalkDir::new(self.downloads_folder().as_path())
            .max_depth(depth)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_file())
            .filter(|entry| {
                if let Some(ext) = entry.path().extension().and_then(|e| e.to_str()) {
                    matches!(ext.to_lowercase().as_str(), "cbz" | "epub")
                } else {
                    false
                }
            })
            .map(|entry| entry.path().to_path_buf())
            .collect()
    }

    pub async fn delete_filename(&self, filename: String, tmpfs: bool) -> std::io::Result<()> {
        let parent = if tmpfs {
            if self.ram_enabled {
                self.tmpfs_path()
            } else {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "tmpfs is not enabled",
                ));
            }
        } else {
            self.downloads_folder()
        };

        let file_path = parent.join(&filename);
        let canonical = tokio::fs::canonicalize(&file_path).await?;
        let base = tokio::fs::canonicalize(&parent).await?;
        if !canonical.starts_with(&base) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "path traversal denied",
            ));
        }
        // Get metadata before removal. Only persistent chapter files are
        // counted: not tmpfs files and not the `.errors` sidecars.
        let counted = !tmpfs
            && file_path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| CHAPTER_FILE_EXTENSION.contains(&ext));
        let file_size = if counted {
            std::fs::metadata(&file_path).ok().map(|m| m.len())
        } else {
            None
        };

        let poster_dir = self.poster_dir();
        let is_poster = file_path.starts_with(&poster_dir)
            || std::fs::canonicalize(&poster_dir).is_ok_and(|dir| {
                std::fs::canonicalize(&file_path).is_ok_and(|path| path.starts_with(dir))
            });

        // Perform the deletion
        tokio::fs::remove_file(&file_path).await?;

        if is_poster {
            self.invalidate_poster_index();
        }

        // Remove the .sdr directory that KOReader creates alongside files
        let _ = tokio::fs::remove_dir_all(sdr_path(&file_path)).await;

        // Update cache only after successful removal
        if let Some(size) = file_size {
            self.subtract_stored_size(size);
        }

        Ok(())
    }

    pub fn get_stored_chapter_and_errors(
        &self,
        id: &ChapterId,
        use_ram: bool,
    ) -> anyhow::Result<
        Option<(
            PathBuf,
            Option<Vec<crate::chapter_downloader::DownloadError>>,
        )>,
    > {
        if let Some(path) = self.get_stored_chapter(id, use_ram) {
            let file_errors = self.errors_source_path(&path)?;

            let errors = match std::fs::read(&file_errors) {
                Ok(buffer) => {
                    serde_json::from_slice::<Vec<crate::chapter_downloader::DownloadError>>(&buffer)
                        .ok()
                }
                Err(_) => None,
            };

            return Ok(Some((path, errors)));
        }

        Ok(None)
    }

    pub fn get_path_to_store_chapter(
        &self,
        id: &ChapterId,
        is_novel: bool,
        use_ram: bool,
    ) -> PathBuf {
        // New chapters should always use the new path format
        self.path_for_chapter(id, is_novel, use_ram)
    }

    pub fn errors_source_path(&self, path: &std::path::Path) -> anyhow::Result<std::path::PathBuf> {
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!(".errors file has no parent directory"))?;

        let file_stem = path
            .file_stem()
            .ok_or_else(|| anyhow::anyhow!(".errors file has no filename stem"))?
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Filename is not valid UTF-8"))?;

        let meta_name = format!(".{}.errors", file_stem);

        Ok(parent.join(meta_name))
    }

    // FIXME depending on `NamedTempFile` here is pretty ugly
    pub async fn persist_chapter(
        &self,
        id: &ChapterId,
        is_novel: bool,
        temporary_file: NamedTempFile,
        errors: &Vec<crate::chapter_downloader::DownloadError>,
        use_ram: bool,
    ) -> Result<PathBuf> {
        let _persist_guard = self.persist_lock.lock().await;
        let to_ram = use_ram && self.ram_enabled;
        let storage_size_limit = self.size_limit();
        let mut current_size = self.cached_storage_size();
        let persisted_chapter_size = Size::from_bytes(temporary_file.as_file().metadata()?.len());

        while !to_ram && current_size + persisted_chapter_size > storage_size_limit {
            debug!(
                "persist_chapter: current storage is {current_size}/{storage_size_limit}, new \
                persisted chapter is {persisted_chapter_size}, attempting to evict"
            );

            let evicted_bytes = self
                .evict_least_recently_modified_chapter()
                .await
                .with_context(|| format!(
                    "while attempting to bring the storage size under the {storage_size_limit} limit (current size: {current_size}, persisted chapter size: {persisted_chapter_size})",
                ))?;

            if evicted_bytes == 0 {
                break;
            }
            let current_bytes = current_size.bytes() as u64;
            current_size = Size::from_bytes(current_bytes.saturating_sub(evicted_bytes));
            self.subtract_stored_size(evicted_bytes);
        }

        // Persist using the new path format
        let path = self.path_for_chapter(id, is_novel, use_ram);
        Self::persist_into(temporary_file, &path)?;

        // Update cache with new file size
        if !to_ram {
            if let Ok(metadata) = std::fs::metadata(&path) {
                self.cached_storage_size
                    .fetch_add(metadata.len(), Ordering::Relaxed);
            }
        }

        if !errors.is_empty() {
            let _ = std::fs::write(
                &self.errors_source_path(&path)?,
                serde_json::to_vec(&errors)?,
            );
        } else {
            let _ = std::fs::remove_file(&self.errors_source_path(&path)?);
        }

        Ok(path)
    }

    /// Publishes `path` without attempting to remount RAM storage.
    ///
    /// For a rollback: the running backend must end up on the directory the
    /// settings file still names, even when the RAM remount for it fails. RAM is
    /// dropped for the session rather than leaving the storage on an unsaved
    /// directory, which would strand every chapter written until restart.
    pub fn restore_downloads_path(&mut self, path: PathBuf) {
        // Unmount anything that was mounted for the directory being abandoned.
        // `disable_ram` resolves the mount point from the current path, so this
        // has to run before the path is republished; otherwise the mount stays
        // in the namespace with nothing referencing it, and `ram_enabled` false
        // means no later call will clean it up.
        self.disable_ram();

        *self
            .downloads_folder_path
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = path;

        self.invalidate_poster_index();
        self.refresh_storage_size();

        self.ram_enabled = false;
        self.ram_size_mb = None;
        self.tmpfs_mount_error = None;
    }

    /// Moves a finished download into place.
    ///
    /// The temporary file is created next to the destination, so the rename is
    /// same-filesystem unless the storage path changed under the job. In that
    /// case the rename fails with `EXDEV`; copy instead.
    ///
    /// The copy goes through a second temporary file in the destination
    /// directory and is published with a rename, so a failed or interrupted
    /// copy never leaves a partial file at the final path, and a symlink at the
    /// final name cannot redirect the write.
    fn persist_into(temporary_file: NamedTempFile, path: &Path) -> Result<()> {
        let destination_dir = path
            .parent()
            .ok_or_else(|| anyhow!("destination {} has no parent", path.display()))?;

        match temporary_file.persist(path) {
            Ok(_) => Ok(()),
            Err(err) if err.error.kind() == std::io::ErrorKind::CrossesDevices => {
                let mut source = err.file;
                // The CBZ writer leaves the cursor at the end of the file.
                source
                    .as_file_mut()
                    .seek(std::io::SeekFrom::Start(0))
                    .with_context(|| "while rewinding the staged chapter")?;

                let mut staged = NamedTempFile::new_in(destination_dir).with_context(|| {
                    format!("while staging a copy in {}", destination_dir.display())
                })?;
                std::io::copy(&mut source, &mut staged)
                    .with_context(|| format!("while copying into {}", path.display()))?;
                staged
                    .persist(path)
                    .map_err(|err| err.error)
                    .with_context(|| format!("while publishing {}", path.display()))?;

                Ok(())
            }
            Err(err) => {
                Err(err.error).with_context(|| format!("while persisting {}", path.display()))
            }
        }
    }

    pub fn set_downloads_folder_path(&mut self, path: PathBuf) -> Result<()> {
        fs::create_dir_all(&path)
            .with_context(|| "while trying to ensure chapter storage exists")?;

        let previous_parent = self
            .downloads_folder()
            .parent()
            .map(std::path::Path::to_path_buf);

        if self.downloads_folder() == path {
            return Ok(());
        }

        // Prepare the new location before publishing the path. A remount that
        // fails here must leave the storage exactly as it was, including the RAM
        // flags, so callers can treat an error as "nothing changed".
        self.remount_tmpfs_if_moved(previous_parent, &path)?;

        *self
            .downloads_folder_path
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = path;

        self.invalidate_poster_index();

        // Update the shared counter in place: replacing the Arc would leave
        // running jobs counting into an orphaned one.
        self.refresh_storage_size();

        Ok(())
    }

    // cache this function
    fn calculate_storage_size(&self) -> Size {
        let size_in_bytes: u64 = self
            .chapter_files_iterator()
            .filter_map(|entry| entry.metadata().ok().map(|metadata| metadata.len()))
            .sum();

        Size::from_bytes(size_in_bytes)
    }

    fn cached_storage_size(&self) -> Size {
        Size::from_bytes(self.cached_storage_size.load(Ordering::Relaxed))
    }

    /// Total size in bytes of persistently stored chapters, read from the
    /// in-memory counter maintained at startup and updated on every
    /// persist/delete. Performs no filesystem I/O.
    pub fn stored_size_bytes(&self) -> u64 {
        self.cached_storage_size.load(Ordering::Relaxed)
    }

    fn refresh_storage_size(&self) {
        self.cached_storage_size.store(
            self.calculate_storage_size().bytes() as u64,
            Ordering::Relaxed,
        );
    }

    async fn evict_least_recently_modified_chapter(&self) -> Result<u64> {
        let chapter_to_evict = self
            .find_least_recently_modified_chapter()?
            .ok_or_else(|| anyhow!("couldn't find any chapters to evict from storage"))?;

        debug!(
            "evict_least_recently_modified_chapter: evicting {}",
            chapter_to_evict.display()
        );

        let evicted_bytes = std::fs::metadata(&chapter_to_evict)
            .map(|m| m.len())
            .unwrap_or(0);

        match tokio::fs::remove_file(&chapter_to_evict).await {
            Ok(_) => {
                let _ = tokio::fs::remove_dir_all(sdr_path(&chapter_to_evict)).await;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(e).with_context(|| {
                    format!("Failed to delete file {}", chapter_to_evict.display())
                });
            }
        }

        Ok(evicted_bytes)
    }

    fn find_least_recently_modified_chapter(&self) -> Result<Option<PathBuf>> {
        let chapter_path = self
            .chapter_files_iterator()
            .filter_map(|entry| {
                let path = entry.path().to_owned();
                let modified = entry.metadata().ok()?.modified().ok()?;

                Some((path, modified))
            })
            .min_by_key(|(_, modified)| *modified)
            .map(|(path, _)| path);

        Ok(chapter_path)
    }

    fn chapter_files_iterator(&self) -> impl Iterator<Item = DirEntry> {
        WalkDir::new(self.downloads_folder().as_path())
            .into_iter()
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let extension = entry.path().extension()?;
                let metadata = entry.metadata().ok()?;

                if !metadata.is_file() || !matches!(extension.to_str(), Some(ext) if CHAPTER_FILE_EXTENSION.contains(&ext))
                {
                    return None;
                }

                Some(entry)

            })
    }
}

#[cfg(test)]
mod tests;

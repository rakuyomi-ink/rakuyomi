use std::path::{Path, PathBuf};

use base64::{engine::general_purpose, Engine as _};
use sha2::{Digest, Sha256};

use crate::model::ChapterId;

use super::ChapterStorage;

impl ChapterStorage {
    // DEPRECATED: This function provides backwards compatibility for the old chapter path format.
    // We should remove it after some versions (enough time for users to have already migrated :eyes:)
    pub(super) fn legacy_chapter_file_name(chapter_id: &ChapterId, is_novel: bool) -> String {
        sanitize_filename::sanitize(format!(
            "{}-{}.{}",
            chapter_id.source_id().value(),
            chapter_id.value(),
            if is_novel { "epub" } else { "cbz" }
        ))
    }

    pub(super) fn chapter_file_name(chapter_id: &ChapterId, is_novel: bool) -> String {
        let mut hasher = Sha256::new();
        hasher.update(chapter_id.source_id().value().as_bytes());
        hasher.update(chapter_id.manga_id().value().as_bytes());
        hasher.update(chapter_id.value().as_bytes());
        let hash_result = hasher.finalize();

        // Use URL-safe base64 encoding without padding for the filename
        let encoded_hash = general_purpose::URL_SAFE_NO_PAD.encode(hash_result);

        format!("{}.{}", encoded_hash, if is_novel { "epub" } else { "cbz" })
    }

    pub(super) fn path_for_chapter(
        &self,
        chapter_id: &ChapterId,
        is_novel: bool,
        use_ram: bool,
    ) -> PathBuf {
        let dir = if use_ram && self.ram_enabled {
            self.tmpfs_path()
        } else {
            self.downloads_folder()
        };
        dir.join(Self::chapter_file_name(chapter_id, is_novel))
    }
}

pub(super) fn sdr_path(file_path: &std::path::Path) -> std::path::PathBuf {
    let parent = file_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new(""));
    let stem = file_path.file_stem().unwrap_or_default();
    parent.join(format!("{}.sdr", stem.to_string_lossy()))
}

/// Whether `name` has the shape `tempfile` gives to its default temporary
/// files: `.tmp` followed by exactly six ASCII alphanumeric characters.
pub(super) fn is_tempfile_generated_name(name: &str) -> bool {
    name.strip_prefix(".tmp").is_some_and(|suffix| {
        suffix.len() == 6 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

pub(super) fn tmpfs_sibling(downloads_folder_path: &Path) -> Option<PathBuf> {
    downloads_folder_path
        .parent()
        .map(|parent| parent.join("tmpfs"))
        .filter(|path| path.is_dir())
}

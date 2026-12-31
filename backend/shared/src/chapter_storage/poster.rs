use std::collections::HashSet;
use std::future::Future;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use anyhow::{Context, Result};
use base64::{engine::general_purpose, Engine as _};
use image::ImageReader;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use tokio_util::sync::CancellationToken;

use reqwest::Request;

use super::index::read_directory_file_names;
use super::ChapterStorage;
use crate::model::MangaId;
use crate::source::decode_image::{decode_argb_to_rgb, decode_image_fast, encode_rgb_to_jpeg};

/// Snapshot of the poster directory contents keyed by poster filename.
pub struct PosterIndex {
    dir: PathBuf,
    files: HashSet<String>,
    failed: bool,
}

impl PosterIndex {
    /// Returns the local poster path for a manga when the indexed directory contains it.
    pub fn path_for(&self, manga_id: &MangaId) -> Option<PathBuf> {
        let file_name = ChapterStorage::poster_file_name(manga_id);
        let path = self.dir.join(file_name.clone());
        if self.failed {
            return path.exists().then_some(path);
        }
        self.files.contains(&file_name).then_some(path)
    }
}

impl ChapterStorage {
    pub(super) fn poster_dir(&self) -> PathBuf {
        self.downloads_folder().join(".posters")
    }

    fn poster_file_name(manga_id: &MangaId) -> String {
        let mut hasher = Sha256::new();
        hasher.update(manga_id.source_id().value().as_bytes());
        hasher.update(manga_id.value().as_bytes());
        format!(
            "{}.jpg",
            general_purpose::URL_SAFE_NO_PAD.encode(hasher.finalize())
        )
    }

    pub(crate) fn path_for_poster(&self, manga_id: &MangaId) -> PathBuf {
        self.poster_dir().join(Self::poster_file_name(manga_id))
    }

    pub(super) fn invalidate_poster_index(&self) {
        self.poster_index_generation.fetch_add(1, Ordering::AcqRel);
        *self
            .poster_index_cache
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    /// Returns the cached poster directory snapshot, scanning it once when missing.
    pub async fn poster_index(&self) -> Arc<PosterIndex> {
        if let Some(index) = self
            .poster_index_cache
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            return index;
        }
        let generation = self.poster_index_generation.load(Ordering::Acquire);
        let dir = self.poster_dir();
        let (files, failed) = match read_directory_file_names(&dir).await {
            Some(files) => (files, false),
            None => (HashSet::new(), true),
        };
        let index = Arc::new(PosterIndex { dir, files, failed });
        if !failed {
            let mut cache = self
                .poster_index_cache
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if self.poster_index_generation.load(Ordering::Acquire) == generation {
                *cache = Some(Arc::clone(&index));
            }
        }
        index
    }

    pub async fn cached_poster<F, Fut>(
        &self,
        token: &CancellationToken,
        manga_id: &MangaId,
        req: F,
    ) -> Result<PathBuf>
    where
        F: Fn() -> Fut,
        Fut: Future<Output = Result<Request>>,
    {
        let file = self.path_for_poster(manga_id);
        if let Some(parent) = file.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        if file.exists() {
            let index = self
                .poster_index_cache
                .read()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone();
            if index.is_some_and(|index| index.path_for(manga_id).is_none()) {
                self.invalidate_poster_index();
            }
            return Ok(file);
        }

        let bytes = download_poster_bytes(token, req).await?;
        let jpeg_data =
            tokio::task::spawn_blocking(move || Self::convert_image_data_to_jpeg(&bytes))
                .await
                .context("spawn_blocking panicked in JPEG conversion")??;
        self.write_poster(&file, jpeg_data).await?;
        Ok(file)
    }

    async fn write_poster(&self, file: &Path, jpeg_data: Vec<u8>) -> Result<()> {
        let file_for_write = file.to_path_buf();
        let poster_index_cache = Arc::clone(&self.poster_index_cache);
        let poster_index_generation = Arc::clone(&self.poster_index_generation);
        tokio::task::spawn_blocking(move || -> Result<()> {
            use std::io::Write as _;

            let parent = file_for_write
                .parent()
                .context("poster path has no parent directory")?;
            let mut temporary =
                NamedTempFile::new_in(parent).context("failed to create temporary poster file")?;
            temporary.write_all(&jpeg_data)?;
            temporary
                .persist(&file_for_write)
                .map_err(|err| err.error)?;
            poster_index_generation.fetch_add(1, Ordering::AcqRel);
            *poster_index_cache
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
            Ok(())
        })
        .await
        .context("spawn_blocking panicked while writing poster")??;
        Ok(())
    }

    pub(super) fn convert_image_data_to_jpeg(data: &[u8]) -> Result<Vec<u8>> {
        const MAX_POSTER_HEIGHT: u32 = 512;
        let (width, height, rgb_pixels) = {
            if let Some(data) = decode_image_fast(data) {
                let image = data?;

                let rgb_pixels = decode_argb_to_rgb(image.width, image.height, &image.data)?;
                (image.width as u32, image.height as u32, rgb_pixels)
            }
            // fallback with image
            else {
                let cursor = Cursor::new(data);
                let rgb_img = ImageReader::new(cursor)
                    .with_guessed_format()
                    .ok()
                    .and_then(|r| r.decode().ok())
                    .map(|img| img.to_rgb8())
                    .context("decode failed")?;

                let width = rgb_img.width();
                let height = rgb_img.height();

                (width, height, rgb_img.to_vec())
            }
        };

        let (width, height, rgb_pixels) =
            Self::resize_poster(width, height, rgb_pixels, MAX_POSTER_HEIGHT)?;

        encode_rgb_to_jpeg(width, height, &rgb_pixels)
    }

    fn resize_poster(
        width: u32,
        height: u32,
        rgb_pixels: Vec<u8>,
        max_height: u32,
    ) -> Result<(u32, u32, Vec<u8>)> {
        if height <= max_height {
            return Ok((width, height, rgb_pixels));
        }
        let target_height = max_height;
        let target_width = ((u64::from(width) * u64::from(target_height) + u64::from(height) / 2)
            / u64::from(height))
        .max(1) as u32;
        let expected_len = width as usize * height as usize * 3;
        if rgb_pixels.len() != expected_len {
            anyhow::bail!(
                "RGB buffer length {} does not match {}x{} image",
                rgb_pixels.len(),
                width,
                height
            );
        }
        let img = image::RgbImage::from_raw(width, height, rgb_pixels)
            .context("failed to create RGB image buffer")?;
        let resized = image::imageops::resize(
            &img,
            target_width,
            target_height,
            image::imageops::FilterType::Triangle,
        );
        Ok((target_width, target_height, resized.into_raw()))
    }
}

async fn download_poster_bytes<F, Fut>(token: &CancellationToken, req: F) -> Result<Vec<u8>>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<Request>>,
{
    let client = crate::tls::shared_client(std::time::Duration::from_secs(30), None, None)?;
    tokio::select! {
        _ = token.cancelled() => Err(anyhow::anyhow!("cancelled")),
        result = async {
            let req = req().await?;
            let res = client.execute(req).await?.error_for_status()?;
            Ok(res.bytes().await?.to_vec())
        } => result,
    }
}

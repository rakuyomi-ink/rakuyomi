use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
use std::fs;

#[cfg(target_os = "linux")]
use anyhow::Context;
use anyhow::Result;
use walkdir::WalkDir;

use crate::model::ChapterId;

use super::ChapterStorage;

impl ChapterStorage {
    /// Switch to RAM-backed tmpfs storage.
    /// tmpfs is mounted at `<parent_of_downloads>/tmpfs/`.
    /// If already mounted, remounts with the new size.
    /// Returns an error (e.g. `EPERM` — need root) on failure.
    #[cfg(target_os = "linux")]
    pub fn enable_ram(&mut self, size_mb: usize) -> Result<()> {
        let ram_path = self.tmpfs_path();

        let result = self.mount_ram_at(&ram_path, size_mb);
        if result.is_err() {
            self.ram_enabled = false;
        }

        result
    }

    /// Mounts (or remounts) RAM storage at `ram_path`.
    ///
    /// Sets the RAM flags only on success, so a caller that must stay
    /// transactional can propagate the error with nothing changed.
    #[cfg(target_os = "linux")]
    fn mount_ram_at(&mut self, ram_path: &Path, size_mb: usize) -> Result<()> {
        match Self::mount_or_remount(ram_path, size_mb) {
            Ok(()) => {
                self.tmpfs_mount_error = None;
                self.ram_enabled = true;
                self.ram_size_mb = Some(size_mb);

                Ok(())
            }
            Err(err) => {
                self.tmpfs_mount_error = Some(format!("{err:#}"));

                Err(err)
            }
        }
    }

    /// Mounts tmpfs at `ram_path`, remounting when something is already there.
    #[cfg(target_os = "linux")]
    fn mount_or_remount(ram_path: &Path, size_mb: usize) -> Result<()> {
        use log::info;
        use nix::errno::Errno;
        use nix::mount::MsFlags;

        fs::create_dir_all(ram_path).with_context(|| {
            format!(
                "failed to create tmpfs mount point at {}",
                ram_path.display()
            )
        })?;

        let mounted = match Self::try_mount(ram_path, size_mb, MsFlags::empty()) {
            Ok(()) => {
                info!("mounted tmpfs at {}", ram_path.display());

                Ok(())
            }
            Err(Errno::EBUSY) => {
                info!("tmpfs already mounted, attempting remount instead...");
                Self::try_mount(ram_path, size_mb, MsFlags::MS_REMOUNT)
                    .map(|()| {
                        info!("remounted tmpfs at {}", ram_path.display());
                    })
                    .map_err(|e| anyhow::anyhow!("remount failed: {e}"))
            }
            Err(e) => Err(anyhow::anyhow!("mount failed: {e}")),
        };

        if let Err(err) = &mounted {
            log::warn!("failed to mount tmpfs at {}: {err}", ram_path.display());
        }

        mounted
    }

    /// A single `mount(2)` attempt; `EBUSY` is reported back to the caller.
    #[cfg(target_os = "linux")]
    fn try_mount(
        ram_path: &Path,
        size_mb: usize,
        flags: nix::mount::MsFlags,
    ) -> Result<(), nix::errno::Errno> {
        use nix::mount::mount;

        let mount_opts = format!("size={size_mb}M");
        mount(
            Some("tmpfs"),
            ram_path,
            Some("tmpfs"),
            flags,
            Some(mount_opts.as_str()),
        )
    }

    #[cfg(target_os = "android")]
    pub fn enable_ram(&mut self, _size_mb: usize) -> Result<()> {
        // Leave the same state as the other unsupported platform: a settings file
        // carried from a Linux device may say RAM is on, and `path_for_chapter`
        // must not then target an unmounted `tmpfs` directory.
        self.ram_enabled = false;
        self.ram_size_mb = None;

        Err(anyhow::anyhow!("Not implemented for Android"))
    }

    #[cfg(all(not(target_os = "linux"), not(target_os = "android")))]
    pub fn enable_ram(&mut self, _size_mb: usize) -> Result<()> {
        self.ram_enabled = false;
        Err(anyhow::anyhow!(
            "RAM-backed storage is only supported on Linux"
        ))
    }

    /// Switch back to persistent disk storage.
    /// Unmounts the tmpfs if it was mounted.
    #[cfg(target_os = "linux")]
    pub fn disable_ram(&mut self) {
        use log::{info, warn};
        use nix::mount::umount;
        if !self.ram_enabled {
            return;
        }
        let ram_path = self.tmpfs_path();
        if let Err(e) = umount(&ram_path) {
            warn!("failed to unmount tmpfs at {}: {e}", ram_path.display());
        } else {
            info!("unmounted tmpfs at {}", ram_path.display());
        }
        let _ = fs::remove_dir(&ram_path);
        self.ram_enabled = false;
        self.ram_size_mb = None;
        self.tmpfs_mount_error = None;
    }

    #[cfg(not(target_os = "linux"))]
    pub fn disable_ram(&mut self) {
        self.ram_enabled = false;
        self.ram_size_mb = None;
        self.tmpfs_mount_error = None;
    }

    /// Returns `true` when writing to tmpfs instead of persistent storage.
    pub fn is_ram_enabled(&self) -> bool {
        self.ram_enabled
    }

    /// Returns the last tmpfs mount error, if any.
    pub fn tmpfs_mount_error(&self) -> Option<&str> {
        self.tmpfs_mount_error.as_deref()
    }

    pub async fn clean_tmpfs(&self) -> Result<()> {
        if !self.ram_enabled {
            return Ok(());
        }

        let ram_path = self.tmpfs_path();
        let mut entries = tokio::fs::read_dir(&ram_path).await?;

        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            let file_type = entry.file_type().await?;

            if file_type.is_dir() {
                tokio::fs::remove_dir_all(&path).await?;
            } else {
                tokio::fs::remove_file(&path).await?;
            }
        }

        Ok(())
    }

    pub async fn evict_tmpfs_older_than_current(
        &self,
        current_chapter_id: &ChapterId,
        is_novel: bool,
    ) -> Result<u64> {
        if !self.ram_enabled {
            return Ok(0);
        }
        let current_path = self.path_for_chapter(current_chapter_id, is_novel, true);
        if !current_path.exists() {
            return Ok(0);
        }
        let current_mtime = tokio::fs::metadata(&current_path).await?.modified()?;

        let mut freed = 0u64;
        for entry in WalkDir::new(self.tmpfs_path())
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            if path == current_path {
                continue;
            }
            if let Some(size) = older_file_size(path, current_mtime).await {
                let _ = tokio::fs::remove_file(path).await;
                freed += size;
            }
        }
        Ok(freed)
    }

    pub async fn tmpfs_full_storage(&self) -> Result<bool> {
        // if tmpfs free < 4kb return true
        if !self.ram_enabled {
            return Ok(false);
        }

        #[cfg(not(target_os = "android"))]
        match nix::sys::statfs::statfs(&self.tmpfs_path()) {
            Ok(stats) => Ok((stats.blocks_available() * (stats.block_size() as u64)) < 4096),
            Err(_) => Ok(false),
        }

        #[cfg(target_os = "android")]
        Ok(false)
    }

    /// tmpfs mount path — sibling of `downloads_folder_path`.
    pub fn tmpfs_path(&self) -> PathBuf {
        let current = self.downloads_folder();
        current.parent().unwrap_or(&current).join("tmpfs")
    }
}

impl ChapterStorage {
    /// Remounts RAM storage when the downloads folder moved to a new parent.
    ///
    /// tmpfs is mounted beside the downloads folder, so a change of parent
    /// leaves the existing mount behind. Split out so the non-Linux build does
    /// not have to cfg out half of an expression.
    #[cfg(target_os = "linux")]
    pub(super) fn remount_tmpfs_if_moved(
        &mut self,
        previous_parent: Option<PathBuf>,
        requested_path: &Path,
    ) -> Result<()> {
        if !self.ram_enabled {
            return Ok(());
        }
        let Some(size_mb) = self.ram_size_mb else {
            return Ok(());
        };

        let requested_parent = requested_path.parent().map(std::path::Path::to_path_buf);
        if previous_parent == requested_parent {
            return Ok(());
        }

        let new_ram_path = Path::new(requested_path)
            .parent()
            .unwrap_or(Path::new(requested_path))
            .join("tmpfs");

        // Unmount the location being abandoned *before* mounting the new one, so
        // a failure here leaves a single live mount rather than two. `disable_ram`
        // resolves from the current path, which still points at the old mount.
        self.disable_ram();

        self.mount_ram_at(&new_ram_path, size_mb)
    }

    /// RAM storage is Linux-only, so there is nothing to remount elsewhere.
    #[cfg(not(target_os = "linux"))]
    pub(super) fn remount_tmpfs_if_moved(
        &mut self,
        _previous_parent: Option<PathBuf>,
        _requested_path: &Path,
    ) -> Result<()> {
        Ok(())
    }
}

async fn older_file_size(path: &Path, current_mtime: std::time::SystemTime) -> Option<u64> {
    let meta = tokio::fs::metadata(path).await.ok()?;
    let mtime = meta.modified().ok()?;
    (mtime < current_mtime).then_some(meta.len())
}

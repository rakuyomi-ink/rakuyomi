use anyhow::Context;
use futures_util::StreamExt;
use log::{error, info, warn};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;
use tempfile::{NamedTempFile, TempDir};
use walkdir::WalkDir;

/// Prefix of the temporary update downloads, also used when cleaning up
/// leftovers from an interrupted download.
const UPDATE_DOWNLOAD_PREFIX: &str = "rakuyomi-update-";

static PLUGIN_DIR: OnceLock<PathBuf> = OnceLock::new();

pub async fn install_update(version: String, build_name: String) -> anyhow::Result<()> {
    let plugin_dir = resolve_plugin_dir().context("Could not get rakuyomi's plugin directory")?;

    let parent_dir = plugin_dir
        .parent()
        .context("Could not get parent directory for plugin")?;

    // Download the asset to a named temporary file created next to the plugin
    // directory. The system temporary directory is not guaranteed to be
    // writable there (on Android it can point to a SELinux-restricted location
    // such as /data/local/tmp), while the plugin directory itself has to be
    // writable for the update to be installed anyway.
    let update_zip_file = download_update_zip(&version, &build_name, parent_dir).await?;

    // Get the path of the temporary file
    let zip_path = update_zip_file.path().to_path_buf();

    // Extract the update - the zip contains a rakuyomi.koplugin folder
    extract_update(&zip_path, &plugin_dir).context("Could not extract update")?;

    // The update_zip_file (TempFile) will be automatically cleaned up when it goes out of scope here
    Ok(())
}

/// Remove the backup directory and leftover update downloads.
pub fn cleanup_update_backup() {
    let plugin_dir = match resolve_plugin_dir() {
        Ok(path) => path,
        Err(e) => {
            warn!("Failed to locate rakuyomi plugin directory: {}", e);
            return;
        }
    };

    cleanup_update_artifacts(&plugin_dir);
}

fn cleanup_update_artifacts(plugin_dir: &Path) {
    cleanup_backup(&plugin_dir.with_extension("koplugin.bak"));

    if let Some(parent_dir) = plugin_dir.parent() {
        cleanup_tmp(parent_dir);
    }
}

fn resolve_plugin_dir() -> anyhow::Result<PathBuf> {
    if let Some(dir) = PLUGIN_DIR.get() {
        return Ok(dir.clone());
    }

    let dir = resolve_plugin_dir_uncached()?;
    let _ = PLUGIN_DIR.set(dir.clone());
    Ok(dir)
}

#[cfg(target_os = "android")]
fn resolve_plugin_dir_uncached() -> anyhow::Result<PathBuf> {
    let paths = [
        "/sdcard/koreader/plugins/rakuyomi.koplugin",
        "/storage/emulated/0/koreader/plugins/rakuyomi.koplugin",
    ];

    let chosen_path = paths
        .iter()
        .find(|&&p| std::path::Path::new(p).exists())
        .cloned()
        .unwrap_or(paths[0]);

    Ok(PathBuf::from(chosen_path))
}

#[cfg(not(target_os = "android"))]
fn resolve_plugin_dir_uncached() -> anyhow::Result<PathBuf> {
    // nosemgrep
    if let Some(parent) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .filter(|parent| is_plugin_directory(parent))
    {
        return Ok(parent);
    }

    // nosemgrep
    if let Some(parent) = std::env::args()
        .next()
        .and_then(|arg| PathBuf::from(arg).parent().map(Path::to_path_buf))
        .filter(|parent| is_plugin_directory(parent))
    {
        return Ok(parent);
    }

    Err(anyhow::anyhow!(
        "Could not locate rakuyomi's plugin directory"
    ))
}

#[cfg(not(target_os = "android"))]
fn is_plugin_directory(path: &Path) -> bool {
    path.is_absolute()
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".koplugin"))
        && path.join("main.lua").is_file()
}

/// Removes leftover update downloads from an interrupted attempt located in
/// `tmp_dir`. Only regular files carrying [`UPDATE_DOWNLOAD_PREFIX`] are
/// removed; directories are left alone because the plugin directory itself
/// (and its backup) live next to the temporary files.
fn cleanup_tmp(tmp_dir: &Path) {
    let entries = match fs::read_dir(tmp_dir) {
        Ok(entries) => entries,
        Err(err) => {
            warn!(
                "Could not list {} to clean up temporary update files: {}",
                tmp_dir.display(),
                err
            );
            return;
        }
    };

    for entry in entries.flatten() {
        let path = entry.path();
        let is_update_download = path.is_file()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(UPDATE_DOWNLOAD_PREFIX));

        if is_update_download {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Downloads the update zip file and saves it to a named temporary file inside
/// `temp_dir`.
async fn download_update_zip(
    version: &str,
    build_name: &str,
    temp_dir: &Path,
) -> anyhow::Result<NamedTempFile> {
    let client = crate::tls::client_builder().build()?;
    let asset_name = format!("rakuyomi-{}.zip", build_name);
    let url = format!(
        "https://github.com/BaconDroid/rakuyomi/releases/download/v{}/{}",
        version, asset_name
    );

    info!("Downloading update from: {}", url);
    let response = client
        .get(&url)
        .header("User-Agent", "rakuyomi")
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .context("Failed to initiate update download")?
        .error_for_status()
        .context("Failed to download update (server error)")?;

    let mut stream = response.bytes_stream();
    let mut downloaded_bytes = 0;

    // Retry loop: attempt twice (once + retry)
    for attempt in 0..2 {
        // Create a named temp file for the download
        let mut update_zip_file = tempfile::Builder::new()
            .prefix(UPDATE_DOWNLOAD_PREFIX)
            .suffix(".zip")
            .tempfile_in(temp_dir)
            .with_context(|| {
                format!(
                    "Could not create named temporary file for download in {}",
                    temp_dir.display()
                )
            })?;

        // Reset stream on retry
        if attempt == 1 {
            // must re-fetch on retry
            let response_retry = client
                .get(&url)
                .header("User-Agent", "rakuyomi")
                .timeout(Duration::from_secs(120))
                .send()
                .await
                .context("Retry: Failed to initiate update download")?
                .error_for_status()
                .context("Retry: Failed to download update (server error)")?;

            stream = response_retry.bytes_stream();
            downloaded_bytes = 0;
        }

        let mut success = true;

        while let Some(item) = stream.next().await {
            let chunk = item.context("Error while downloading file chunk")?;

            if let Err(e) = update_zip_file.write_all(&chunk) {
                warn!("Write failed: {}", e);
                success = false;
                break;
            }

            downloaded_bytes += chunk.len();
        }

        if success {
            // Flush
            if let Err(e) = update_zip_file.flush() {
                warn!("Flush failed: {}", e);
                success = false;
            }
        }

        if success {
            info!(
                "Update downloaded successfully ({} bytes) and saved to temporary file: {}",
                downloaded_bytes,
                update_zip_file.path().display()
            );
            return Ok(update_zip_file); // SUCCESS
        }

        // If fail > retry. Only this attempt's file is discarded: it is the
        // NamedTempFile created above, which removes itself on drop, while
        // other downloads in the directory may belong to a concurrent update.
        if attempt == 0 {
            info!("Retrying download...");
        }
    }

    anyhow::bail!("Failed to download update after retry")
}

/// Orchestrates the update extraction, backup, installation, and rollback/cleanup.
fn extract_update(zip_path: &Path, plugin_dir: &Path) -> anyhow::Result<()> {
    let parent_dir = plugin_dir
        .parent()
        .context("Could not get parent directory for plugin")?;

    // 1. Extract zip to a temporary directory
    let temp_dir = extract_zip_to_temp(zip_path, parent_dir)?;

    // 2. Backup existing plugin directory
    let backup_dir = backup_existing_plugin(plugin_dir)
        .context("Could not back up the installed plugin; aborting update")?;

    // 3. Attempt to install the new files
    let install_result = perform_installation(temp_dir.path(), plugin_dir);

    // 4. Handle result: leave backup on success (startup will clean it up), rollback on failure.
    match install_result {
        Ok(_) => {
            info!("Update installed successfully to: {}", plugin_dir.display());
            Ok(())
        }
        Err(install_err) => {
            error!("Failed to install update: {}", install_err);
            rollback_update(plugin_dir, &backup_dir);
            // Return the original error that triggered the rollback
            Err(install_err.context("Update installation failed, rollback attempted"))
        }
    }
    // The temp_dir will be automatically cleaned up when it goes out of scope here
}

/// Extracts the contents of a zip file to a temporary directory.
fn extract_zip_to_temp(zip_path: &Path, parent_dir: &Path) -> anyhow::Result<TempDir> {
    let file = fs::File::open(zip_path).context("Failed to open zip file")?;
    let mut archive = zip::ZipArchive::new(file).context("Failed to read zip archive")?;
    let temp_dir =
        tempfile::tempdir_in(parent_dir).context("Failed to create temporary directory")?;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;
        let outpath = match file.enclosed_name() {
            Some(path) => {
                let mut target_path = temp_dir.path().to_path_buf();
                for component in path.components().skip(1) {
                    // Skip the top-level folder in zip
                    target_path.push(component);
                }
                target_path
            }
            None => continue,
        };

        if file.is_dir() {
            fs::create_dir_all(&outpath)
                .with_context(|| format!("Failed to create directory: {}", outpath.display()))?;
        } else {
            if let Some(p) = outpath.parent() {
                if !p.exists() {
                    fs::create_dir_all(p).with_context(|| {
                        format!("Failed to create parent directory: {}", p.display())
                    })?;
                }
            }
            let mut outfile = fs::File::create(&outpath)
                .with_context(|| format!("Failed to create output file: {}", outpath.display()))?;
            io::copy(&mut file, &mut outfile).with_context(|| {
                format!("Failed to copy file contents to: {}", outpath.display())
            })?;
        }
    }
    info!(
        "Update extracted to temporary directory: {}",
        temp_dir.path().display()
    );
    Ok(temp_dir)
}

/// Backs up the existing plugin directory by renaming it.
fn backup_existing_plugin(plugin_dir: &Path) -> anyhow::Result<std::path::PathBuf> {
    let backup_dir = plugin_dir.with_extension("koplugin.bak");
    if backup_dir.exists() {
        fs::remove_dir_all(&backup_dir).context("Failed to remove existing backup directory")?;
    }
    if plugin_dir.exists() {
        fs::rename(plugin_dir, &backup_dir)
            .context("Failed to rename plugin directory to backup location")?;
        info!(
            "Backed up existing plugin directory to: {}",
            backup_dir.display()
        );
    }
    Ok(backup_dir)
}

/// Moves files from the temporary extraction directory to the final plugin directory.
fn perform_installation(temp_dir_path: &Path, plugin_dir: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(plugin_dir).context("Failed to create new plugin directory")?;
    for entry in WalkDir::new(temp_dir_path)
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let relative_path = entry
            .path()
            .strip_prefix(temp_dir_path)
            .context("Failed to strip prefix from temp path")?;
        let target_path = plugin_dir.join(relative_path);

        if entry.file_type().is_dir() {
            fs::create_dir_all(&target_path).with_context(|| {
                format!("Failed to create directory: {}", target_path.display())
            })?;
        } else {
            // Ensure parent directory exists before moving file
            if let Some(parent) = target_path.parent() {
                fs::create_dir_all(parent).with_context(|| {
                    format!(
                        "Failed to create parent directory for file: {}",
                        target_path.display()
                    )
                })?;
            }
            fs::rename(entry.path(), &target_path).with_context(|| {
                format!(
                    "Failed to move file from {} to {}",
                    entry.path().display(),
                    target_path.display()
                )
            })?;
        }
    }
    Ok(())
}

fn cleanup_backup(backup_dir: &Path) {
    if backup_dir.exists() {
        if let Err(e) = fs::remove_dir_all(backup_dir) {
            warn!(
                "Failed to remove backup directory {}: {}",
                backup_dir.display(),
                e
            );
        } else {
            info!("Removed backup directory: {}", backup_dir.display());
        }
    }
}

/// Rolls back a failed update attempt.
fn rollback_update(plugin_dir: &Path, backup_dir: &Path) {
    info!("Attempting to rollback update...");
    if !backup_dir.exists() {
        warn!(
            "Rollback skipped: Backup directory {} not found.",
            backup_dir.display()
        );
        return;
    }

    if plugin_dir.exists() {
        if let Err(remove_err) = fs::remove_dir_all(plugin_dir) {
            error!(
                "Rollback step failed: Could not remove partially updated directory {}: {}",
                plugin_dir.display(),
                remove_err
            );
        }
    }

    if let Err(restore_err) = fs::rename(backup_dir, plugin_dir) {
        error!(
            "Rollback failed: Could not restore backup from {} to {}: {}",
            backup_dir.display(),
            plugin_dir.display(),
            restore_err
        );
    } else {
        info!(
            "Rollback successful: Restored backup to {}",
            plugin_dir.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "android"))]
    #[test]
    fn plugin_dir_name_must_end_with_koplugin() {
        let temp = tempfile::tempdir().expect("temporary directory");
        let plugin = temp.path().join("rakuyomi.koplugin");
        fs::create_dir(&plugin).expect("create plugin directory");
        assert!(
            !is_plugin_directory(&plugin),
            "the plugin entry point is required before cleanup may target a directory"
        );

        fs::write(plugin.join("main.lua"), b"--").expect("write entry point");
        assert!(is_plugin_directory(&plugin));

        let other_plugin = temp.path().join("other.koplugin");
        fs::create_dir(&other_plugin).expect("create plugin directory");
        fs::write(other_plugin.join("main.lua"), b"--").expect("write entry point");
        assert!(is_plugin_directory(&other_plugin));

        let plain = temp.path().join("rakuyomi");
        fs::create_dir(&plain).expect("create directory");
        fs::write(plain.join("main.lua"), b"--").expect("write entry point");
        assert!(
            !is_plugin_directory(&plain),
            "the directory name must end with .koplugin"
        );
    }

    #[test]
    fn cleanup_update_artifacts_removes_backup_and_leftover_downloads() {
        let temp_dir = tempfile::tempdir().expect("temporary directory");
        let plugin_dir = temp_dir.path().join("rakuyomi.koplugin");
        let backup_dir = plugin_dir.with_extension("koplugin.bak");
        let download = temp_dir
            .path()
            .join(format!("{}interrupted.zip", UPDATE_DOWNLOAD_PREFIX));
        let unrelated = temp_dir.path().join("keep.txt");

        fs::create_dir(&plugin_dir).expect("create plugin directory");
        fs::create_dir(&backup_dir).expect("create backup directory");
        fs::write(&download, b"zip").expect("write leftover download");
        fs::write(&unrelated, b"keep").expect("write unrelated file");

        cleanup_update_artifacts(&plugin_dir);

        assert!(!backup_dir.exists(), "backup directory should be removed");
        assert!(!download.exists(), "leftover download should be removed");
        assert!(plugin_dir.exists(), "plugin directory must be kept");
        assert!(unrelated.exists(), "unrelated files must be kept");
    }

    #[test]
    fn cleanup_tmp_removes_only_update_downloads() {
        let temp_dir = tempfile::tempdir().expect("temporary directory");
        let download = temp_dir
            .path()
            .join(format!("{}123.zip", UPDATE_DOWNLOAD_PREFIX));
        let prefixed_dir = temp_dir
            .path()
            .join(format!("{}extracted", UPDATE_DOWNLOAD_PREFIX));
        let plugin_dir = temp_dir.path().join("rakuyomi.koplugin");
        let unrelated = temp_dir.path().join("keep.txt");

        fs::write(&download, b"zip").expect("write download");

        for dir in [&prefixed_dir, &plugin_dir] {
            fs::create_dir(dir).expect("create directory");
        }
        fs::write(&unrelated, b"keep").expect("write unrelated file");

        cleanup_tmp(temp_dir.path());

        assert!(!download.exists(), "leftover download should be removed");
        assert!(prefixed_dir.exists(), "directories must never be removed");
        assert!(
            plugin_dir.exists(),
            "plugin directory must never be removed"
        );
        assert!(unrelated.exists(), "unrelated files must be kept");
    }
}

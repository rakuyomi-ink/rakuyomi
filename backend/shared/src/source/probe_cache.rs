use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use anyhow::{anyhow, Context, Result};
use serde::Serialize;

use crate::source::{BlockingSource, SourceMeta};

pub(crate) fn cached_probe<T>(probe: &Mutex<Option<Result<Arc<T>, String>>>) -> Option<Arc<T>> {
    probe
        .try_lock()
        .ok()?
        .as_ref()
        .and_then(|outcome| outcome.as_ref().ok())
        .cloned()
}

pub(crate) fn ensure_probed<T>(
    probe: &Mutex<Option<Result<Arc<T>, String>>>,
    subject: &str,
    run: impl FnOnce() -> Result<T>,
) -> Result<Arc<T>> {
    let mut guard = probe.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cached) = guard.as_ref() {
        return cached.clone().map_err(|error| anyhow!("{error}"));
    }
    let outcome = run().map(Arc::new).map_err(|error| format!("{error:#}"));
    if let Err(error) = &outcome {
        log::warn!("failed to probe {subject}: {error}");
    }
    *guard = Some(outcome.clone());
    outcome.map_err(|error| anyhow!("{error}"))
}

pub(crate) fn path(path: &Path, strip_suffixes: &[&str], probe_suffix: &str) -> PathBuf {
    let name = path.file_name().and_then(|n| n.to_str());
    let name = name.unwrap_or_default();
    let stem = strip_suffixes.iter().find_map(|s| name.strip_suffix(s));
    let stem = stem.unwrap_or(name);
    path.with_file_name(format!("{stem}{probe_suffix}"))
}

pub(crate) fn fingerprint(path: &Path, label: &str) -> Result<(u64, Option<u128>)> {
    let metadata =
        fs::metadata(path).with_context(|| format!("failed to stat {label} {}", path.display()))?;
    let mtime_ns = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos());
    Ok((metadata.len(), mtime_ns))
}

pub(crate) fn read_meta(path: &Path) -> Result<Option<SourceMeta>> {
    let meta_path = BlockingSource::meta_source_path(path)?;
    if !meta_path.exists() {
        return Ok(None);
    }
    let meta: SourceMeta = serde_json::from_str(
        &fs::read_to_string(&meta_path)
            .with_context(|| format!("failed to read meta file {:?}", meta_path))?,
    )?;
    Ok(Some(meta))
}

pub(crate) fn write<T: Serialize>(path: &Path, cache_path: &Path, cache: &T) {
    let result = serde_json::to_vec(cache)
        .map_err(anyhow::Error::from)
        .and_then(|bytes| fs::write(cache_path, bytes).map_err(anyhow::Error::from));
    if let Err(err) = result {
        log::warn!("failed to write probe cache for {}: {err}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_strips_first_matching_suffix_in_slice_order() {
        let file = Path::new("/tmp/plugin.mangayomi.js");
        assert_eq!(
            path(file, &[".js", ".mangayomi.js"], ".probe.json"),
            Path::new("/tmp/plugin.mangayomi.probe.json")
        );
        assert_eq!(
            path(file, &[".mangayomi.js", ".js"], ".probe.json"),
            Path::new("/tmp/plugin.probe.json")
        );
    }

    #[test]
    fn path_falls_back_when_no_suffix_matches() {
        let file = Path::new("/tmp/plugin.js");
        assert_eq!(
            path(file, &[".mangayomi.dart", ".mangayomi.js"], ".probe.json"),
            Path::new("/tmp/plugin.js.probe.json")
        );
    }

    #[test]
    fn path_falls_back_when_name_is_missing_or_has_no_extension() {
        assert_eq!(
            path(Path::new("/tmp/plugin"), &[".js"], ".probe.json"),
            Path::new("/tmp/plugin.probe.json")
        );
        assert_eq!(
            path(Path::new("/"), &[".js"], ".probe.json"),
            Path::new("/.probe.json")
        );
        assert_eq!(
            path(Path::new(""), &[".js"], ".probe.json"),
            Path::new(".probe.json")
        );
    }
}

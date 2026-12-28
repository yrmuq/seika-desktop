//! Persistent XDG disk cache for avatars, chat attachments and external previews.
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

pub(crate) const AVATAR_MAX_BYTES: usize = 5 * 1024 * 1024;
pub(crate) const AVATAR_TTL: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_BUCKET_FILES: usize = 512;
const MAX_BUCKET_BYTES: u64 = 512 * 1024 * 1024;

fn root_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".cache"))
        })?;
    Some(base.join(seika_core::APP_ID))
}

pub(crate) fn hash_key(input: &str) -> String {
    let mut h1: u64 = 0xcbf29ce484222325;
    let mut h2: u64 = 0x84222325cbf29ce4;
    for &b in input.as_bytes() {
        h1 ^= u64::from(b);
        h1 = h1.wrapping_mul(0x100000001b3);
        h2 = h2.wrapping_mul(0x100000001b3);
        h2 ^= u64::from(b).wrapping_add(0x9e);
    }
    format!("{h1:016x}{h2:016x}")
}

fn entry_path_in(root: &Path, bucket: &str, key: &str) -> PathBuf {
    root.join(bucket).join(format!("{}.bin", hash_key(key)))
}

fn read_from(root: &Path, bucket: &str, key: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let path = entry_path_in(root, bucket, key);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes as u64 {
        return None;
    }
    std::fs::read(&path).ok()
}

fn read_fresh_from(
    root: &Path,
    bucket: &str,
    key: &str,
    max_bytes: usize,
    max_age: Duration,
) -> Option<Vec<u8>> {
    let path = entry_path_in(root, bucket, key);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes as u64 {
        return None;
    }
    let modified = meta.modified().ok()?;
    if SystemTime::now().duration_since(modified).ok()? > max_age {
        return None;
    }
    std::fs::read(&path).ok()
}

fn write_to(root: &Path, bucket: &str, key: &str, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    let dir = root.join(bucket);
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let target = entry_path_in(root, bucket, key);
    let tmp = dir.join(format!(
        ".tmp-{}-{}",
        std::process::id(),
        uuid::Uuid::now_v7()
    ));
    if std::fs::write(&tmp, bytes).is_ok() {
        if std::fs::rename(&tmp, &target).is_err() {
            let _ = std::fs::remove_file(&tmp);
        } else {
            prune_bucket(&dir);
        }
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn prune_bucket(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, SystemTime, u64)> = Vec::new();
    let mut total_bytes: u64 = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(".tmp-"))
        {
            continue;
        }
        if let Ok(meta) = entry.metadata()
            && meta.is_file()
        {
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let len = meta.len();
            total_bytes = total_bytes.saturating_add(len);
            files.push((path, mtime, len));
        }
    }
    if files.len() <= MAX_BUCKET_FILES && total_bytes <= MAX_BUCKET_BYTES {
        return;
    }
    files.sort_by_key(|(_, mtime, _)| *mtime);
    let mut count = files.len();
    for (path, _, len) in files {
        if count <= MAX_BUCKET_FILES && total_bytes <= MAX_BUCKET_BYTES {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            count = count.saturating_sub(1);
            total_bytes = total_bytes.saturating_sub(len);
        }
    }
}

pub(crate) fn read(bucket: &str, key: &str, max_bytes: usize) -> Option<Vec<u8>> {
    let root = root_dir()?;
    read_from(&root, bucket, key, max_bytes)
}

/// Read only the header, never decode an image on the UI thread.
pub(crate) fn image_dimensions(bucket: &str, key: &str) -> Option<(u32, u32)> {
    use std::io::{Cursor, Read};
    let file = std::fs::File::open(entry_path_in(&root_dir()?, bucket, key)).ok()?;
    let mut header = Vec::new();
    file.take(64 * 1024).read_to_end(&mut header).ok()?;
    image::ImageReader::new(Cursor::new(header))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

pub(crate) fn read_fresh(
    bucket: &str,
    key: &str,
    max_bytes: usize,
    max_age: Duration,
) -> Option<Vec<u8>> {
    let root = root_dir()?;
    read_fresh_from(&root, bucket, key, max_bytes, max_age)
}

pub(crate) fn write(bucket: &str, key: &str, bytes: &[u8]) {
    let Some(root) = root_dir() else {
        return;
    };
    write_to(&root, bucket, key, bytes);
}

pub(crate) fn remove(bucket: &str, key: &str) {
    let Some(root) = root_dir() else {
        return;
    };
    let _ = std::fs::remove_file(entry_path_in(&root, bucket, key));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_hash_determinism() {
        assert_eq!(hash_key("bot-1"), hash_key("bot-1"));
        assert_ne!(hash_key("bot-1"), hash_key("bot-2"));
        assert_eq!(hash_key("bot-1").len(), 32);

        let dir = tempfile::tempdir().unwrap();
        write_to(dir.path(), "avatars", "bot-1", b"pngbytes");
        assert_eq!(
            read_from(dir.path(), "avatars", "bot-1", 1024).as_deref(),
            Some(b"pngbytes".as_slice())
        );
        assert_eq!(
            read_fresh_from(
                dir.path(),
                "avatars",
                "bot-1",
                1024,
                Duration::from_secs(60)
            )
            .as_deref(),
            Some(b"pngbytes".as_slice())
        );
        assert!(read_from(dir.path(), "avatars", "bot-1", 4).is_none());
    }
}

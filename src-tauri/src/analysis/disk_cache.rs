//! A content-keyed disk cache of extracted file models, so unchanged files
//! are not parsed again in later sessions.
//!
//! Entries are keyed by the file's content ID, path and grammar together with
//! the application and analyzer versions. Each entry is a header line, which
//! repeats that key and holds a SHA-256 digest of the model, followed by the
//! model's JSON, so a damaged, foreign or colliding entry is never used:
//! anything that fails a check is a miss and is removed. Entries are written atomically, and the least recently used are
//! evicted past the size limit. Models hold declarations, signatures and
//! documentation, never source text; frozen snapshots and source blobs are
//! never written. The folder is private to the user.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::model::FileModel;
use super::parse::Grammar;
use super::snapshot::ANALYZER_VERSION;
use crate::error::{AppError, AppResult};
use crate::git::ObjectId;
use crate::settings::write_atomic;

/// Eviction keeps the cache at most this fraction of its limit.
const EVICT_TO: f64 = 0.9;
/// Largest entry kept, in bytes.
const MAX_ENTRY_BYTES: u64 = 16 * 1024 * 1024;

/// Everything an extracted model depends on.
#[derive(Debug, Clone, Copy)]
pub struct EntryKey<'a> {
    pub content: &'a ObjectId,
    pub path: &'a str,
    pub grammar: Grammar,
}

/// The first line of an entry; the model's JSON follows it.
#[derive(Serialize, Deserialize)]
struct Header {
    version: String,
    content: String,
    path: String,
    grammar: String,
    /// SHA-256 of the model's JSON.
    digest: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The disk cache of one data folder.
pub struct DiskCache {
    dir: PathBuf,
    limit: u64,
    version: String,
    /// Bytes written since the last eviction pass.
    written: AtomicU64,
}

impl DiskCache {
    /// A cache in `dir` holding at most `limit` bytes.
    pub fn new(dir: PathBuf, limit: u64) -> Self {
        Self {
            dir,
            limit,
            version: format!("{}+{ANALYZER_VERSION}", env!("CARGO_PKG_VERSION")),
            written: AtomicU64::new(0),
        }
    }

    /// The most bytes the cache keeps.
    pub fn limit(&self) -> u64 {
        self.limit
    }

    fn entry_path(&self, key: EntryKey<'_>) -> PathBuf {
        let mut hasher = Sha256::new();
        for part in [
            self.version.as_str(),
            key.content.as_str(),
            key.path,
            &format!("{:?}", key.grammar),
        ] {
            hasher.update((part.len() as u64).to_le_bytes());
            hasher.update(part.as_bytes());
        }
        let digest: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        self.dir.join(&digest[..2]).join(format!("{digest}.json"))
    }

    fn header(&self, key: EntryKey<'_>, digest: String) -> Header {
        Header {
            version: self.version.clone(),
            content: key.content.as_str().to_owned(),
            path: key.path.to_owned(),
            grammar: format!("{:?}", key.grammar),
            digest,
        }
    }

    /// The model in `bytes`, if they are an intact entry for `key`.
    fn decode(&self, bytes: &[u8], key: EntryKey<'_>) -> Option<FileModel> {
        let split = bytes.iter().position(|&b| b == b'\n')?;
        let (head, body) = (&bytes[..split], &bytes[split + 1..]);
        let header: Header = serde_json::from_slice(head).ok()?;
        let expected = self.header(key, sha256_hex(body));
        let intact = header.version == expected.version
            && header.content == expected.content
            && header.path == expected.path
            && header.grammar == expected.grammar
            && header.digest == expected.digest;
        intact.then(|| serde_json::from_slice(body).ok()).flatten()
    }

    /// The cached model, if any. Reading marks the entry recently used.
    pub fn get(&self, key: EntryKey<'_>) -> Option<FileModel> {
        let path = self.entry_path(key);
        let bytes = std::fs::read(&path).ok()?;
        let model = self.decode(&bytes, key);
        if model.is_some() {
            if let Ok(file) = std::fs::File::options().write(true).open(&path) {
                let _ = file.set_modified(SystemTime::now());
            }
        } else {
            // Damaged, foreign or colliding: never used again.
            let _ = std::fs::remove_file(&path);
        }
        model
    }

    /// Stores a model; failures only cost a later parse.
    pub fn put(&self, key: EntryKey<'_>, model: &FileModel) {
        // Compact JSON never contains a raw line break.
        let Ok(body) = serde_json::to_vec(model) else {
            return;
        };
        let Ok(mut bytes) = serde_json::to_vec(&self.header(key, sha256_hex(&body))) else {
            return;
        };
        bytes.push(b'\n');
        bytes.extend_from_slice(&body);
        if bytes.len() as u64 > MAX_ENTRY_BYTES {
            return;
        }
        let path = self.entry_path(key);
        if path.exists() {
            return;
        }
        if let Some(parent) = path.parent() {
            if create_private_dir(parent).is_err() {
                return;
            }
        }
        if write_atomic(&path, &bytes).is_ok() {
            self.written
                .fetch_add(bytes.len() as u64, Ordering::Relaxed);
        }
    }

    /// Evicts once enough was written since the last pass.
    pub fn evict_if_due(&self) {
        if self.written.load(Ordering::Relaxed) > self.limit / 16 {
            self.evict();
        }
    }

    /// Removes the least recently used entries until the cache fits.
    pub fn evict(&self) {
        self.written.store(0, Ordering::Relaxed);
        let mut entries = list_entries(&self.dir);
        let mut total: u64 = entries.iter().map(|e| e.1).sum();
        if total <= self.limit {
            return;
        }
        let target = (self.limit as f64 * EVICT_TO) as u64;
        entries.sort_by_key(|e| e.2);
        for (path, size, _) in entries {
            if total <= target {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

/// Entries under `dir`: path, size and last use.
fn list_entries(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut found = Vec::new();
    let Ok(shards) = std::fs::read_dir(dir) else {
        return found;
    };
    for shard in shards.flatten() {
        let Ok(files) = std::fs::read_dir(shard.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            if let Ok(meta) = file.metadata() {
                let used = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                found.push((path, meta.len(), used));
            }
        }
    }
    found
}

/// Bytes used by the cache in `dir`.
pub fn usage(dir: &Path) -> u64 {
    list_entries(dir).iter().map(|e| e.1).sum()
}

/// Removes every entry in `dir`. Models in memory, frozen windows, settings
/// and worktrees are not affected.
pub fn clear(dir: &Path) -> AppResult<()> {
    match std::fs::remove_dir_all(dir) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
            Err(AppError::io("Clearing the cache", &error))
        }
        _ => Ok(()),
    }
}

/// Creates a folder only the current user can read (where the platform
/// supports permissions; per-user application data elsewhere).
pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::model::AnalysisStatus;
    use crate::analysis::parse::SourceLanguage;

    fn model(lines: u32) -> FileModel {
        let mut model = FileModel::empty(3, SourceLanguage::Rust, AnalysisStatus::Complete);
        model.lines = lines;
        model.documentation = Some("Docs.".into());
        model
    }

    fn id(c: char) -> ObjectId {
        ObjectId::parse(&c.to_string().repeat(40)).unwrap()
    }

    #[test]
    fn stores_and_finds_models_by_content_path_and_grammar() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::new(dir.path().join("models"), 1 << 20);
        let content = id('a');
        let key = EntryKey {
            content: &content,
            path: "src/lib.rs",
            grammar: Grammar::Rust,
        };
        assert_eq!(cache.get(key), None);
        cache.put(key, &model(7));
        assert_eq!(cache.get(key), Some(model(7)));
        let other_path = EntryKey {
            path: "src/other.rs",
            ..key
        };
        assert_eq!(cache.get(other_path), None);
        let other = id('b');
        assert_eq!(
            cache.get(EntryKey {
                content: &other,
                ..key
            }),
            None
        );
        assert!(usage(&dir.path().join("models")) > 0);
        clear(&dir.path().join("models")).unwrap();
        assert_eq!(cache.get(key), None);
        assert_eq!(usage(&dir.path().join("models")), 0);
    }

    #[test]
    fn drops_damaged_entries_and_entries_of_other_versions() {
        let dir = tempfile::tempdir().unwrap();
        let cache = DiskCache::new(dir.path().to_path_buf(), 1 << 20);
        let content = id('c');
        let key = EntryKey {
            content: &content,
            path: "a.py",
            grammar: Grammar::Python,
        };
        cache.put(key, &model(1));
        let path = cache.entry_path(key);
        std::fs::write(&path, b"{ damaged").unwrap();
        assert_eq!(cache.get(key), None);
        assert!(!path.exists());

        // Valid JSON whose model no longer matches its digest.
        cache.put(key, &model(1));
        let intact = std::fs::read(&path).unwrap();
        let text = String::from_utf8(intact.clone()).unwrap();
        std::fs::write(&path, text.replace("Docs.", "Doc!.")).unwrap();
        assert_eq!(cache.get(key), None);
        assert!(!path.exists());

        // An entry written by another version.
        std::fs::write(&path, &intact).unwrap();
        assert_eq!(cache.get(key), Some(model(1)));
        let other = DiskCache {
            version: "0.0.0+0".into(),
            ..DiskCache::new(dir.path().to_path_buf(), 1 << 20)
        };
        std::fs::create_dir_all(other.entry_path(key).parent().unwrap()).unwrap();
        std::fs::write(other.entry_path(key), &intact).unwrap();
        assert_eq!(other.get(key), None);
        assert!(!other.entry_path(key).exists());
    }

    #[test]
    fn evicts_the_least_recently_used_entries_past_the_limit() {
        let dir = tempfile::tempdir().unwrap();
        let probe = DiskCache::new(dir.path().to_path_buf(), u64::MAX);
        let ids: Vec<ObjectId> = ['1', '2', '3', '4'].map(id).to_vec();
        let keys: Vec<EntryKey<'_>> = ids
            .iter()
            .map(|content| EntryKey {
                content,
                path: "m.ts",
                grammar: Grammar::TypeScript,
            })
            .collect();
        for (age, key) in keys.iter().enumerate() {
            probe.put(*key, &model(1));
            let file = std::fs::File::options()
                .write(true)
                .open(probe.entry_path(*key))
                .unwrap();
            let when = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000 + age as u64);
            file.set_modified(when).unwrap();
        }
        let size = usage(dir.path()) / 4;
        // Room for two entries after eviction (90% of the limit).
        let cache = DiskCache::new(dir.path().to_path_buf(), size * 3);
        cache.evict();
        let kept: Vec<bool> = keys.iter().map(|k| cache.entry_path(*k).exists()).collect();
        assert_eq!(kept, [false, false, true, true]);
    }
}

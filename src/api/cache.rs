//! Credential-scoped, disposable metadata. Never store raw /me or time-entry responses.
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{hash_map::RandomState, HashMap, HashSet},
    fs::{self, File, OpenOptions},
    hash::BuildHasher,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex, MutexGuard};

const VERSION: u32 = 1;
pub const DEFAULT_TTL_SECS: u64 = 24 * 60 * 60;
const MAX_JITTER_BPS: u16 = 2000;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum CacheMode {
    #[default]
    Normal,
    Refresh,
    Disabled,
}

#[derive(Clone, Copy)]
pub struct CacheOptions {
    pub mode: CacheMode,
    pub ttl: Duration,
}

impl Default for CacheOptions {
    fn default() -> Self {
        Self {
            mode: CacheMode::Normal,
            ttl: Duration::from_secs(DEFAULT_TTL_SECS),
        }
    }
}

pub struct MetadataCache {
    directory: Option<PathBuf>,
    options: CacheOptions,
    // Also coalesces concurrent reads in this process. Refresh means once per invocation.
    fetched: Mutex<HashSet<String>>,
    warned: AtomicBool,
}

#[derive(Default, Serialize, Deserialize)]
struct Contents {
    version: u32,
    entries: HashMap<String, Entry>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    fetched_at: u64,
    // Sample once on each fill, not on reads. Default preserves older cache files.
    #[serde(default)]
    jitter_bps: u16,
    value: Value,
}

impl Entry {
    fn is_fresh(&self, now: u64, ttl: Duration) -> bool {
        // Clock rollback and invalid jitter must not make entries immortal.
        let Some(age) = now.checked_sub(self.fetched_at) else {
            return false;
        };
        if self.jitter_bps > MAX_JITTER_BPS {
            return false;
        }
        let ttl = ttl.as_secs();
        // Only subtract jitter: --cache-ttl remains a strict maximum age. Use u128
        // so even a very large user-supplied TTL cannot overflow this multiplication.
        let jitter = (u128::from(ttl) * u128::from(self.jitter_bps) / 10_000) as u64;
        age < ttl - jitter
    }
}

pub struct CacheGuard<'a> {
    cache: &'a MetadataCache,
    fetched: MutexGuard<'a, HashSet<String>>,
    // Keep the stable lock inode even when clearing the cache.
    _lock: Option<File>,
    contents: Contents,
    persistent: bool,
}

impl MetadataCache {
    pub fn new(base_url: &str, token: &str, options: CacheOptions) -> Self {
        let root = directories::ProjectDirs::from("studio.watercooler", "labs", "toggl-cli")
            .map(|dirs| dirs.cache_dir().join("metadata-v1"));
        Self::at(root, base_url, token, options)
    }

    pub(super) fn at(
        root: Option<PathBuf>,
        base_url: &str,
        token: &str,
        options: CacheOptions,
    ) -> Self {
        let digest = Sha256::digest(format!("toggl-cli-cache-v1\0{base_url}\0{token}"));
        Self {
            directory: root.map(|root| root.join(format!("{digest:x}"))),
            options,
            fetched: Mutex::new(HashSet::new()),
            warned: AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub fn disabled() -> Self {
        Self::at(
            None,
            "test",
            "test",
            CacheOptions {
                mode: CacheMode::Disabled,
                ..Default::default()
            },
        )
    }

    pub fn request_state_directory(&self) -> Option<PathBuf> {
        self.directory
            .as_ref()
            .map(|directory| directory.join("requests"))
    }

    pub fn enabled(&self) -> bool {
        self.options.mode != CacheMode::Disabled && !self.options.ttl.is_zero()
    }

    fn warn(&self, error: impl std::fmt::Display) {
        if !self.warned.swap(true, Ordering::Relaxed) {
            eprintln!("Warning: metadata cache unavailable ({error}); using the API instead");
        }
    }

    /// Serialize refreshes and mutations across processes, without blocking the async runtime.
    pub async fn lock(&self) -> CacheGuard<'_> {
        let fetched = self.fetched.lock().await;
        let mut guard = CacheGuard {
            cache: self,
            fetched,
            _lock: None,
            contents: Contents {
                version: VERSION,
                ..Default::default()
            },
            persistent: false,
        };
        let Some(directory) = &self.directory else {
            return guard;
        };
        let file = match open_lock(directory) {
            Ok(file) => file,
            Err(error) => {
                self.warn(error);
                return guard;
            }
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(35);
        loop {
            match file.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock)
                    if tokio::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => {
                    self.warn(error);
                    return guard;
                }
            }
        }
        guard._lock = Some(file);
        guard.persistent = true;
        match fs::read(directory.join("entries.json")) {
            Ok(bytes) => match serde_json::from_slice::<Contents>(&bytes) {
                Ok(contents) if contents.version == VERSION => guard.contents = contents,
                Ok(_) => (), // Schema upgrades are cold starts.
                Err(error) => self.warn(error),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => {
                self.warn(error);
                guard.persistent = false;
            }
        }
        guard
    }

    pub async fn clear(&self) -> io::Result<()> {
        let mut guard = self.lock().await;
        guard.contents.entries.clear();
        guard.fetched.clear();
        guard.save()
    }
}

impl CacheGuard<'_> {
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        if !self.cache.enabled()
            || !self.persistent
            || (self.cache.options.mode == CacheMode::Refresh && !self.fetched.contains(key))
        {
            return None;
        }
        let entry = self.contents.entries.get(key)?;
        // TTL and its sampled jitter are never extended or rerolled on reads.
        if !entry.is_fresh(now(), self.cache.options.ttl) {
            return None;
        }
        serde_json::from_value(entry.value.clone()).ok()
    }

    pub fn has_cached_reads(&self) -> bool {
        [
            "projects",
            "tasks",
            "clients",
            "workspaces",
            "default-workspace",
        ]
        .iter()
        .any(|key| !self.fetched.contains(*key) && self.get::<Value>(key).is_some())
    }

    pub fn put<T: Serialize + ?Sized>(&mut self, key: &str, value: &T) {
        if !self.cache.enabled() || !self.persistent {
            return;
        }
        if let Ok(value) = serde_json::to_value(value) {
            self.contents.entries.insert(
                key.into(),
                Entry {
                    fetched_at: now(),
                    // Independently randomized per resource/fill, including resources
                    // populated together by the bundled bootstrap. No new RNG dependency.
                    jitter_bps: (RandomState::new().hash_one(key) % (u64::from(MAX_JITTER_BPS) + 1))
                        as u16,
                    value,
                },
            );
            self.fetched.insert(key.into());
        }
    }

    /// Invalidation still applies to --no-cache writes, and happens while holding the refresh lock.
    pub fn invalidate(&mut self, keys: &[&str]) {
        for key in keys {
            self.contents.entries.remove(*key);
            self.fetched.remove(*key);
        }
    }

    pub fn invalidate_tags(&mut self) {
        self.contents
            .entries
            .retain(|key, _| !key.starts_with("tags:"));
        self.fetched.retain(|key| !key.starts_with("tags:"));
    }

    pub fn invalidate_all(&mut self) {
        self.contents.entries.clear();
        self.fetched.clear();
    }

    pub fn persist(&self) {
        if let Err(error) = self.save() {
            self.cache.warn(error);
        }
    }

    fn save(&self) -> io::Result<()> {
        let Some(directory) = &self.cache.directory else {
            return Ok(());
        };
        if !self.persistent {
            return Err(io::Error::other("could not lock/read metadata cache"));
        }
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut temp, &self.contents)?;
        temp.flush()?;
        temp.persist(directory.join("entries.json"))
            .map_err(|e| e.error)?;
        Ok(())
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub(super) fn open_lock(directory: &Path) -> io::Result<File> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(directory)?;
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(directory.join("cache.lock"))
}

#[cfg(test)]
mod tests;

use super::*;

fn cache(root: &Path, token: &str, options: CacheOptions) -> MetadataCache {
    MetadataCache::at(Some(root.into()), "https://example.test/v9", token, options)
}

#[test]
fn default_ttl_is_one_day_in_both_cache_and_cli() {
    use clap::Parser;
    let args = crate::arguments::CommandLineArguments::try_parse_from(["toggl"]).unwrap();
    assert_eq!(CacheOptions::default().ttl, Duration::from_secs(86_400));
    assert_eq!(args.cache_ttl, CacheOptions::default().ttl.as_secs());
}

#[test]
fn jitter_expires_between_eighty_and_one_hundred_percent_of_the_ttl() {
    for ttl in [0, 1, 4, 5, 900, 86_400, u64::MAX] {
        for jitter_bps in [0, 1, 999, MAX_JITTER_BPS] {
            let entry = Entry {
                fetched_at: 0,
                jitter_bps,
                value: Value::Null,
            };
            let expiry = ttl - (u128::from(ttl) * u128::from(jitter_bps) / 10_000) as u64;
            assert!(!entry.is_fresh(expiry, Duration::from_secs(ttl)));
            if expiry > 0 {
                assert!(entry.is_fresh(expiry - 1, Duration::from_secs(ttl)));
            }
            assert!(!entry.is_fresh(ttl, Duration::from_secs(ttl)));
        }
    }
    let entry = Entry {
        fetched_at: 100,
        jitter_bps: 0,
        value: Value::Null,
    };
    assert!(!entry.is_fresh(99, CacheOptions::default().ttl));
    let invalid = Entry {
        jitter_bps: MAX_JITTER_BPS + 1,
        ..entry
    };
    assert!(!invalid.is_fresh(100, CacheOptions::default().ttl));
}

#[tokio::test]
async fn jitter_is_persisted_per_resource_and_not_rerolled_on_reads() {
    let dir = tempfile::tempdir().unwrap();
    let first = cache(dir.path(), "token", CacheOptions::default());
    {
        let mut guard = first.lock().await;
        for key in [
            "projects",
            "tasks",
            "clients",
            "workspaces",
            "default-workspace",
        ] {
            guard.put(key, &vec![42]);
            assert!(guard.contents.entries[key].jitter_bps <= MAX_JITTER_BPS);
        }
        guard.persist();
    }
    let path = first.directory.as_ref().unwrap().join("entries.json");
    let saved = fs::read(&path).unwrap();
    let stored: Contents = serde_json::from_slice(&saved).unwrap();
    // Separate clients stand in for fresh invocations sharing the on-disk cache.
    for _ in 0..3 {
        let second = cache(dir.path(), "token", CacheOptions::default());
        let guard = second.lock().await;
        for (key, entry) in &stored.entries {
            assert_eq!(guard.get::<Vec<i64>>(key), Some(vec![42]));
            assert_eq!(guard.contents.entries[key].jitter_bps, entry.jitter_bps);
            assert_eq!(guard.contents.entries[key].fetched_at, entry.fetched_at);
        }
        assert_eq!(fs::read(&path).unwrap(), saved);
    }
}

#[tokio::test]
async fn per_resource_jitter_and_custom_ttl_control_cache_reads() {
    let dir = tempfile::tempdir().unwrap();
    let first = cache(dir.path(), "token", CacheOptions::default());
    {
        let mut guard = first.lock().await;
        for (key, jitter_bps) in [("projects", 0), ("tasks", MAX_JITTER_BPS)] {
            guard.put(key, &vec![42]);
            let entry = guard.contents.entries.get_mut(key).unwrap();
            entry.fetched_at = now() - 75_000; // Between the 19.2h and 24h boundaries.
            entry.jitter_bps = jitter_bps;
        }
        guard.persist();
    }
    let guard = first.lock().await;
    assert_eq!(guard.get::<Vec<i64>>("projects"), Some(vec![42]));
    assert!(guard.get::<Vec<i64>>("tasks").is_none());
    drop(guard);
    let short_ttl = cache(
        dir.path(),
        "token",
        CacheOptions {
            ttl: Duration::from_secs(900),
            ..Default::default()
        },
    );
    assert!(short_ttl.lock().await.get::<Vec<i64>>("projects").is_none());
}

#[test]
fn older_entries_without_jitter_use_the_configured_maximum_age() {
    let entry: Entry = serde_json::from_str(r#"{"fetched_at":100,"value":[]}"#).unwrap();
    assert_eq!(entry.jitter_bps, 0);
    assert!(entry.is_fresh(999, Duration::from_secs(900)));
    assert!(!entry.is_fresh(1000, Duration::from_secs(900)));
}

#[test]
fn cache_directory_matches_existing_v1_entries() {
    let root = Path::new("metadata-v1");
    let cache = cache(root, "secret-token", CacheOptions::default());
    assert_eq!(
        cache.directory.unwrap(),
        root.join("68d1cd1105260f1615950ebcaf9f868443718cfeafa06ebbac0c1e2cc9a79beb")
    );
}

#[tokio::test]
async fn persists_without_tokens_and_isolates_credentials_and_origins() {
    let dir = tempfile::tempdir().unwrap();
    let first = cache(dir.path(), "secret-token", CacheOptions::default());
    {
        let mut guard = first.lock().await;
        guard.put("projects", &vec![42]);
        guard.persist();
    }
    let second = cache(dir.path(), "secret-token", CacheOptions::default());
    assert_eq!(
        second.lock().await.get::<Vec<i64>>("projects"),
        Some(vec![42])
    );
    for other in [
        cache(dir.path(), "different-token", CacheOptions::default()),
        MetadataCache::at(
            Some(dir.path().into()),
            "https://other.test/v9",
            "secret-token",
            CacheOptions::default(),
        ),
    ] {
        assert!(other.lock().await.get::<Vec<i64>>("projects").is_none());
    }
    let path = first.directory.as_ref().unwrap().join("entries.json");
    assert!(!path.to_string_lossy().contains("secret-token"));
    assert!(!fs::read_to_string(&path).unwrap().contains("secret-token"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(first.directory.as_ref().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
}

#[tokio::test]
async fn expiry_clock_rollback_schema_and_corruption_are_misses() {
    let dir = tempfile::tempdir().unwrap();
    let cache = cache(
        dir.path(),
        "token",
        CacheOptions {
            ttl: Duration::from_secs(10),
            ..Default::default()
        },
    );
    {
        let mut guard = cache.lock().await;
        guard.put("projects", &vec![1]);
        for timestamp in [now() - 10, now() + 60] {
            guard
                .contents
                .entries
                .get_mut("projects")
                .unwrap()
                .fetched_at = timestamp;
            assert!(guard.get::<Vec<i64>>("projects").is_none());
        }
        guard.contents.version = VERSION + 1;
        guard.persist();
    }
    assert!(cache.lock().await.get::<Vec<i64>>("projects").is_none());
    fs::write(
        cache.directory.as_ref().unwrap().join("entries.json"),
        "broken",
    )
    .unwrap();
    let mut guard = cache.lock().await;
    assert!(guard.get::<Vec<i64>>("projects").is_none());
    guard.put("projects", &vec![2]);
    guard.persist();
    drop(guard);
    assert_eq!(
        cache.lock().await.get::<Vec<i64>>("projects"),
        Some(vec![2])
    );
}

#[tokio::test]
async fn refresh_is_once_per_invocation_and_clear_keeps_the_lock_inode() {
    let dir = tempfile::tempdir().unwrap();
    let normal = cache(dir.path(), "token", CacheOptions::default());
    let mut guard = normal.lock().await;
    guard.put("projects", &vec![1]);
    guard.persist();
    drop(guard);
    let refresh = cache(
        dir.path(),
        "token",
        CacheOptions {
            mode: CacheMode::Refresh,
            ..Default::default()
        },
    );
    let mut guard = refresh.lock().await;
    assert!(guard.get::<Vec<i64>>("projects").is_none());
    guard.put("projects", &vec![2]);
    guard.persist();
    drop(guard);
    assert_eq!(
        refresh.lock().await.get::<Vec<i64>>("projects"),
        Some(vec![2])
    );
    refresh.clear().await.unwrap();
    assert!(normal.lock().await.get::<Vec<i64>>("projects").is_none());
    assert!(
        normal
            .directory
            .as_ref()
            .unwrap()
            .join("cache.lock")
            .exists()
    );
}

#[tokio::test]
async fn disabled_caching_does_not_prevent_invalidation() {
    let dir = tempfile::tempdir().unwrap();
    let normal = cache(dir.path(), "token", CacheOptions::default());
    let mut guard = normal.lock().await;
    guard.put("projects", &vec![1]);
    guard.persist();
    drop(guard);
    let disabled = cache(
        dir.path(),
        "token",
        CacheOptions {
            mode: CacheMode::Disabled,
            ..Default::default()
        },
    );
    let mut guard = disabled.lock().await;
    assert!(guard.get::<Vec<i64>>("projects").is_none());
    guard.put("projects", &vec![2]);
    guard.invalidate(&["projects"]);
    guard.persist();
    drop(guard);
    assert!(normal.lock().await.get::<Vec<i64>>("projects").is_none());
}

#[tokio::test]
async fn inaccessible_storage_is_not_an_empty_success() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("file");
    fs::write(&root, "not a directory").unwrap();
    let cache = cache(&root, "token", CacheOptions::default());
    let mut guard = cache.lock().await;
    assert!(guard.get::<Vec<i64>>("projects").is_none());
    guard.put("projects", &vec![1]);
    guard.persist(); // Best effort; the caller still uses its actual network response.
    drop(guard);
    assert!(cache.clear().await.is_err());
}

mod native;

use crate::error;
use crate::models;
use async_trait::async_trait;
use error::StorageError;
use keyring_core::{Entry, Error};
#[cfg(test)]
use mockall::automock;
use models::ResultWithDefaultError;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const DEFAULT_PROFILE: &str = "default";

pub struct Credentials {
    pub api_token: String,
}

#[cfg_attr(test, automock)]
#[async_trait]
pub trait CredentialsStorage {
    fn read(&self) -> ResultWithDefaultError<Credentials>;
    fn persist(&self, api_token: String) -> ResultWithDefaultError<()>;
    fn clear(&self) -> ResultWithDefaultError<()>;
}

pub struct KeyringStorage {
    keyring: Entry,
}

impl KeyringStorage {
    pub fn new(keyring: Entry) -> KeyringStorage {
        Self { keyring }
    }
}

impl CredentialsStorage for KeyringStorage {
    fn read(&self) -> ResultWithDefaultError<Credentials> {
        self.keyring
            .get_password()
            .map(|api_token| Credentials { api_token })
            .map_err(|keyring_err| match keyring_err {
                Error::NoEntry => Box::new(StorageError::Read),
                _ => Box::new(StorageError::Unknown) as Box<dyn std::error::Error + Send>,
            })
    }

    fn persist(&self, api_token: String) -> ResultWithDefaultError<()> {
        match self.keyring.set_password(api_token.as_str()) {
            Err(keyring_err) => {
                eprintln!("Error writing to keyring: {keyring_err}");
                Err(Box::new(StorageError::Write))
            }
            Ok(_) => Ok(()),
        }
    }

    fn clear(&self) -> ResultWithDefaultError<()> {
        match self.keyring.delete_credential() {
            Err(Error::NoEntry) => Ok(()),
            Err(keyring_err) => {
                eprintln!("Error deleting from keyring: {keyring_err}");
                Err(Box::new(StorageError::Delete))
            }
            Ok(_) => Ok(()),
        }
    }
}

pub struct EnvironmentStorage {
    token: String,
}

impl EnvironmentStorage {
    pub fn new(token: String) -> EnvironmentStorage {
        Self { token }
    }
}

impl CredentialsStorage for EnvironmentStorage {
    fn read(&self) -> ResultWithDefaultError<Credentials> {
        Ok(Credentials {
            api_token: self.token.clone(),
        })
    }
    fn persist(&self, _api_token: String) -> ResultWithDefaultError<()> {
        Err(Box::new(StorageError::EnvironmentOverride))
    }
    fn clear(&self) -> ResultWithDefaultError<()> {
        Err(Box::new(StorageError::EnvironmentOverride))
    }
}

pub fn get_storage(profile: Option<&str>) -> ResultWithDefaultError<Box<dyn CredentialsStorage>> {
    storage_with(
        profile,
        std::env::var("TOGGL_API_TOKEN").ok(),
        native::entry,
    )
}

fn storage_with(
    profile: Option<&str>,
    token: Option<String>,
    entry: impl FnOnce(&str, &str) -> keyring_core::Result<Entry>,
) -> ResultWithDefaultError<Box<dyn CredentialsStorage>> {
    if profile.is_none() {
        if let Some(api_token) = token {
            return Ok(Box::new(EnvironmentStorage::new(api_token)));
        }
    }

    // Keep the legacy service/user pair so upgrading does not lose credentials.
    let username = profile.unwrap_or(DEFAULT_PROFILE);
    let keyring = entry("togglcli", username)
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    Ok(Box::new(KeyringStorage::new(keyring)))
}

fn get_profiles_path() -> PathBuf {
    directories::ProjectDirs::from("studio.watercooler", "labs", "toggl-cli")
        .unwrap()
        .config_local_dir()
        .join("profiles.json")
}

pub fn list_profiles() -> Vec<String> {
    read_profiles(&get_profiles_path())
}

fn read_profiles(path: &Path) -> Vec<String> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return vec![],
        Err(err) => {
            eprintln!("Warning: failed to read profiles: {err}");
            return vec![];
        }
    };
    serde_json::from_str(&content).unwrap_or_else(|err| {
        eprintln!("Warning: failed to parse profiles: {err}");
        vec![]
    })
}

fn write_profiles(path: &Path, profiles: &[String]) -> ResultWithDefaultError<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    }
    let content = serde_json::to_string_pretty(profiles)
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    fs::write(path, content).map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    Ok(())
}

pub fn add_profile(name: &str) -> ResultWithDefaultError<()> {
    add_profile_at(&get_profiles_path(), name)
}

fn add_profile_at(path: &Path, name: &str) -> ResultWithDefaultError<()> {
    let mut profiles = read_profiles(path);
    if profiles.iter().any(|profile| profile == name) {
        return Ok(());
    }
    profiles.push(name.to_string());
    profiles.sort();
    profiles.dedup();
    write_profiles(path, &profiles)
}

pub fn remove_profile(name: &str) -> ResultWithDefaultError<()> {
    remove_profile_at(&get_profiles_path(), name)
}

fn remove_profile_at(path: &Path, name: &str) -> ResultWithDefaultError<()> {
    let mut profiles = read_profiles(path);
    let before = profiles.len();
    profiles.retain(|profile| profile != name);
    if profiles.len() == before {
        return Ok(());
    }
    write_profiles(path, &profiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_profiles_path() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let path = dir.path().join("profiles.json");
        (dir, path)
    }

    #[test]
    fn environment_token_does_not_open_the_keyring() {
        let storage = storage_with(None, Some("env-token".into()), |_, _| {
            panic!("environment authentication must not open the keyring")
        })
        .unwrap();
        assert_eq!(storage.read().unwrap().api_token, "env-token");
        assert!(storage.persist("new-token".into()).is_err());
        assert!(storage.clear().is_err());
    }

    #[test]
    fn profiles_override_tokens_and_preserve_legacy_keyring_identity() {
        for profile in [None, Some("default"), Some("work")] {
            let token = profile.map(|_| "ignored-env-token".into());
            let storage = storage_with(profile, token, |service, user| {
                assert_eq!(service, "togglcli");
                assert_eq!(user, profile.unwrap_or("default"));
                use keyring_core::api::CredentialStoreApi;
                keyring_core::mock::Store::new()?.build(service, user, None)
            })
            .unwrap();
            assert!(storage.read().is_err());
            storage.persist("saved-token".into()).unwrap();
            assert_eq!(storage.read().unwrap().api_token, "saved-token");
            storage.clear().unwrap();
            storage.clear().unwrap();
            assert!(storage.read().is_err());
        }
    }

    #[test]
    fn missing_file_reads_as_empty() {
        let (_dir, path) = temp_profiles_path();
        assert_eq!(read_profiles(&path), Vec::<String>::new());
    }

    #[test]
    fn add_profile_creates_sorted_file() {
        let (_dir, path) = temp_profiles_path();
        add_profile_at(&path, "work").expect("add work");
        add_profile_at(&path, "default").expect("add default");
        add_profile_at(&path, "personal").expect("add personal");
        assert_eq!(
            read_profiles(&path),
            vec!["default", "personal", "work"]
                .into_iter()
                .map(String::from)
                .collect::<Vec<String>>()
        );
    }

    #[test]
    fn add_profile_is_idempotent() {
        let (_dir, path) = temp_profiles_path();
        add_profile_at(&path, "work").expect("add work");
        add_profile_at(&path, "work").expect("add work again");
        assert_eq!(read_profiles(&path), vec!["work".to_string()]);
    }

    #[test]
    fn remove_profile_takes_out_entry() {
        let (_dir, path) = temp_profiles_path();
        add_profile_at(&path, "work").expect("add work");
        remove_profile_at(&path, "work").expect("remove work");
        assert!(read_profiles(&path).is_empty());
    }

    #[test]
    fn removing_unknown_profile_is_a_noop() {
        let (_dir, path) = temp_profiles_path();
        remove_profile_at(&path, "ghost").expect("remove unknown profile");
        assert!(!path.exists());
    }
}

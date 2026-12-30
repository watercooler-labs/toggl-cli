mod native;

use crate::api::server::Server;
use crate::error;
use crate::models;
use async_trait::async_trait;
use error::StorageError;
use keyring_core::{Entry, Error};
#[cfg(test)]
use mockall::automock;
use models::ResultWithDefaultError;
use sha2::{Digest, Sha256};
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
    server: Server,
}

impl KeyringStorage {
    pub fn new(keyring: Entry, server: Server) -> KeyringStorage {
        Self { keyring, server }
    }
}

impl CredentialsStorage for KeyringStorage {
    fn read(&self) -> ResultWithDefaultError<Credentials> {
        self.keyring
            .get_password()
            .map(|api_token| Credentials { api_token })
            .map_err(|keyring_err| match keyring_err {
                Error::NoEntry => Box::new(StorageError::Read(self.server.clone())),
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

pub fn get_storage(
    server: &Server,
    profile: Option<&str>,
) -> ResultWithDefaultError<Box<dyn CredentialsStorage>> {
    storage_with(
        server,
        profile,
        std::env::var("TOGGL_API_TOKEN").ok(),
        native::entry,
    )
}

fn storage_with(
    server: &Server,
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
    let username = keyring_user(server, profile.unwrap_or(DEFAULT_PROFILE));
    let keyring = entry("togglcli", &username)
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    Ok(Box::new(KeyringStorage::new(keyring, server.clone())))
}

fn keyring_user(server: &Server, profile: &str) -> String {
    if server.is_default() {
        profile.to_string()
    } else {
        format!("{profile}@{}", server.base_url())
    }
}

fn profiles_file_name(server: &Server) -> String {
    if server.is_default() {
        "profiles.json".to_string()
    } else {
        let digest = hex::encode(Sha256::digest(server.base_url()));
        format!("profiles-{digest}.json")
    }
}

fn get_profiles_path(server: &Server) -> PathBuf {
    directories::ProjectDirs::from("studio.watercooler", "labs", "toggl-cli")
        .unwrap()
        .config_local_dir()
        .join(profiles_file_name(server))
}

pub fn list_profiles(server: &Server) -> Vec<String> {
    read_profiles(&get_profiles_path(server))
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

pub fn add_profile(server: &Server, name: &str) -> ResultWithDefaultError<()> {
    add_profile_at(&get_profiles_path(server), name)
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

pub fn remove_profile(server: &Server, name: &str) -> ResultWithDefaultError<()> {
    remove_profile_at(&get_profiles_path(server), name)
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
        let storage = storage_with(
            &Server::default(),
            None,
            Some("env-token".into()),
            |_, _| panic!("environment authentication must not open the keyring"),
        )
        .unwrap();
        assert_eq!(storage.read().unwrap().api_token, "env-token");
        assert!(storage.persist("new-token".into()).is_err());
        assert!(storage.clear().is_err());
    }

    #[test]
    fn profiles_override_tokens_and_preserve_legacy_keyring_identity() {
        for profile in [None, Some("default"), Some("work")] {
            let token = profile.map(|_| "ignored-env-token".into());
            let storage = storage_with(&Server::default(), profile, token, |service, user| {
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
    fn saved_tokens_and_profiles_are_separate_for_each_server() {
        let toggl = Server::default();
        let first = Server::parse("https://one.example.com/api/v9").unwrap();
        let second = Server::parse("https://track.eu.toggl.com/api/v9").unwrap();
        assert_eq!(keyring_user(&toggl, "work"), "work");
        assert_eq!(
            keyring_user(&first, "work"),
            "work@https://one.example.com/api/v9"
        );
        assert_eq!(profiles_file_name(&toggl), "profiles.json");
        assert_eq!(
            profiles_file_name(&first),
            "profiles-821b6a0cc1cd425c907b0fd1737fc5127cceea9552b203323f935ddb01092edc.json"
        );
        assert_ne!(profiles_file_name(&first), profiles_file_name(&second));
        for server in [&first, &second] {
            storage_with(server, Some("work"), None, |_, user| {
                assert_eq!(user, keyring_user(server, "work"));
                use keyring_core::api::CredentialStoreApi;
                keyring_core::mock::Store::new()?.build("togglcli", user, None)
            })
            .unwrap();
        }
    }

    #[test]
    fn missing_tokens_name_the_selected_server() {
        let custom = Server::parse("https://one.example.com/api/v9").unwrap();
        let message = StorageError::Read(custom.clone()).to_string();
        assert!(message.contains(custom.base_url()));
        assert!(!message.contains("track.toggl.com"));
        let toggl = StorageError::Read(Server::default()).to_string();
        assert!(toggl.contains("https://track.toggl.com/profile"));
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

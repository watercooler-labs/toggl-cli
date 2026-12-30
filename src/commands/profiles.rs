use crate::api::cache::CacheOptions;
use crate::api::client::{ApiClient, V9ApiClient};
use crate::api::server::Server;
use crate::credentials;
use crate::credentials::DEFAULT_PROFILE;
use crate::models::ResultWithDefaultError;
use colored::Colorize;
use serde::Serialize;
use tokio::task::JoinHandle;

#[derive(Serialize)]
struct ProfileInfo {
    name: String,
    email: Option<String>,
    active: bool,
}

pub struct ProfilesListCommand;

impl ProfilesListCommand {
    pub async fn execute(
        server: &Server,
        active_profile: Option<&str>,
        json_flag: bool,
        proxy: Option<String>,
        cache_options: CacheOptions,
    ) -> ResultWithDefaultError<()> {
        // The `default` profile may exist in the keyring without being
        // registered in profiles.json (e.g. auth done before profiles
        // existed), so always include it.
        let mut profiles = credentials::list_profiles(server);
        if !profiles.iter().any(|profile| profile == DEFAULT_PROFILE) {
            profiles.push(DEFAULT_PROFILE.to_string());
            profiles.sort();
        }

        // Without an explicit profile the CLI falls back to `default`,
        // as resolved in main.rs.
        let active = active_profile.unwrap_or(DEFAULT_PROFILE);
        // Profiles without a stored token still get an entry, so they show
        // up as not authenticated instead of disappearing from the list.
        let mut handles: Vec<(String, Option<JoinHandle<Option<String>>>)> = vec![];
        for profile_name in profiles {
            let client = credentials::get_storage(server, Some(&profile_name))
                .ok()
                .and_then(|storage| storage.read().ok())
                .and_then(|creds| {
                    V9ApiClient::with_cache_options(server, creds, proxy.clone(), cache_options)
                        .ok()
                });
            let handle = client.map(|client| {
                tokio::spawn(
                    async move { client.get_user_profile().await.ok().map(|user| user.email) },
                )
            });
            handles.push((profile_name, handle));
        }

        let mut entries: Vec<ProfileInfo> = vec![];
        for (profile_name, handle) in handles {
            let email = match handle {
                Some(handle) => handle.await.unwrap_or(None),
                None => None,
            };
            entries.push(ProfileInfo {
                active: profile_name == active,
                email,
                name: profile_name,
            });
        }

        if json_flag {
            // Matches the JSON printing convention of the other list
            // entities in list.rs.
            let json_string = serde_json::to_string_pretty(&entries)
                .expect("failed to serialize profiles to JSON");
            println!("{json_string}");
            return Ok(());
        }

        for entry in entries {
            let marker = if entry.active { "*" } else { " " };
            let status = if entry.active {
                " (active)".blue().to_string()
            } else {
                String::new()
            };
            let user_info = match entry.email {
                Some(email) => email.green().to_string(),
                None => "(not authenticated)".yellow().to_string(),
            };
            println!("{marker} {:<10} {user_info}{status}", entry.name);
        }

        Ok(())
    }
}

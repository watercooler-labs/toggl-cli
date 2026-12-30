mod api;
mod arguments;
mod commands;
mod config;
mod constants;
mod credentials;
mod error;
mod models;
mod parcel;
mod picker;
#[cfg(test)]
mod test_support;
mod time_entry_rows;
mod utilities;

use api::cache::{CacheMode, CacheOptions, MetadataCache};
use api::client::V9ApiClient;
use api::server::Server;
use arguments::Command::Api;
use arguments::Command::Auth;
use arguments::Command::Completions;
use arguments::Command::Config;
use arguments::Command::Continue;
use arguments::Command::CreateProject;
use arguments::Command::CreateTag;
use arguments::Command::Current;
use arguments::Command::Delete;
use arguments::Command::DeleteProject;
use arguments::Command::DeleteTag;
use arguments::Command::Edit;
use arguments::Command::List;
use arguments::Command::Log;
use arguments::Command::Logout;
use arguments::Command::Project;
use arguments::Command::RenameProject;
use arguments::Command::RenameTag;
use arguments::Command::Running;
use arguments::Command::Start;
use arguments::Command::Stop;
use arguments::Command::Tag;
use arguments::{CommandLineArguments, ConfigSubCommand, ProjectCommand, TagCommand};
use clap::Parser;
use commands::api::ApiCommand;
use commands::auth::AuthenticationCommand;
use commands::cont::ContinueCommand;
use commands::create_project::CreateProjectCommand;
use commands::create_tag::CreateTagCommand;
use commands::delete::DeleteCommand;
use commands::delete_project::DeleteProjectCommand;
use commands::delete_tag::DeleteTagCommand;
use commands::edit::EditCommand;
use commands::list::ListCommand;
use commands::log::LogCommand;
use commands::profiles::ProfilesListCommand;
use commands::rename_project::RenameProjectCommand;
use commands::rename_tag::RenameTagCommand;
use commands::running::RunningTimeEntryCommand;
use commands::start::StartCommand;
use commands::stop::{StopCommand, StopCommandOrigin};
use credentials::get_storage;
use credentials::Credentials;
use models::ResultWithDefaultError;
use std::io;

#[tokio::main]
async fn main() -> ResultWithDefaultError<()> {
    let parsed_args = CommandLineArguments::parse();
    match execute_subcommand(parsed_args).await {
        Ok(()) => Ok(()),
        Err(error) => {
            // Errors go to stderr and the process exits nonzero so callers
            // can rely on the exit code and pipe stdout safely. Only some
            // errors end in a newline, so normalise to exactly one.
            eprintln!("{}", error.to_string().trim_end());
            std::process::exit(1);
        }
    }
}

async fn execute_subcommand(args: CommandLineArguments) -> ResultWithDefaultError<()> {
    // Clap checks conflicts within a command level, but global flags can be split
    // across levels. Reject that combination before reading credentials or writing.
    if args.refresh && args.no_cache {
        return Err(Box::new(std::io::Error::other(
            "--refresh cannot be combined with --no-cache",
        )));
    }
    let command = args.cmd;
    // Profiles take a separate path, so check every list before resolving credentials.
    if let Some(List(list)) = &command {
        if !matches!(
            list.entity,
            None | Some(arguments::Entity::TimeEntry { .. })
        ) {
            if list.verbose {
                return Err(Box::new(io::Error::other(
                    "--verbose is only supported for time entries",
                )));
            }
            if list.since.is_some() || list.until.is_some() {
                return Err(Box::new(io::Error::other(
                    "--since and --until are only supported for time entries",
                )));
            }
        }
        if matches!((list.since, list.until), (Some(start), Some(end)) if start >= end) {
            return Err(Box::new(io::Error::other(
                "--until must be later than --since (exclusive end date). For one day, set --until to the following day.",
            )));
        }
    }
    let picker = picker::get_picker(args.fzf);
    if let Some(directory) = args.directory {
        if !directory.exists() {
            return Err(Box::new(error::ArgumentError::DirectoryNotFound(directory)));
        }
        if !directory.is_dir() {
            return Err(Box::new(error::ArgumentError::NotADirectory(directory)));
        }
        std::env::set_current_dir(directory).expect("Couldn't set current directory");
    }
    // Local utility commands must remain usable even when configuration is broken.
    let (server, resolved_profile) = if matches!(&command, Some(Config { .. } | Completions { .. }))
    {
        (Server::default(), None)
    } else {
        (
            Server::from_env()?,
            resolve_profile(args.profile.as_deref())?,
        )
    };
    let cache_options = CacheOptions {
        mode: if args.no_cache {
            CacheMode::Disabled
        } else if args.refresh {
            CacheMode::Refresh
        } else {
            CacheMode::Normal
        },
        ttl: std::time::Duration::from_secs(args.cache_ttl),
    };
    let get_default_api_client = || {
        get_api_client(
            &server,
            args.proxy.clone(),
            resolved_profile.as_deref(),
            cache_options,
        )
    };
    match command {
        None => RunningTimeEntryCommand::execute(get_default_api_client()?).await?,
        Some(subcommand) => match subcommand {
            arguments::Command::Cache {
                command: arguments::CacheCommand::Clear,
            } => {
                get_default_api_client()?.clear_cache().await?;
                println!("Metadata cache cleared for the selected account");
            }
            Stop => {
                StopCommand::execute(&get_default_api_client()?, StopCommandOrigin::CommandLine)
                    .await?;
            }

            Api {
                path,
                method,
                raw_field,
                field,
                input,
            } => {
                ApiCommand::execute(
                    get_default_api_client()?,
                    &path,
                    &method,
                    &raw_field,
                    &field,
                    input,
                )
                .await?
            }

            Continue { id: Some(id), .. } => {
                ContinueCommand::execute_by_id(get_default_api_client()?, id).await?
            }
            Continue {
                id: None,
                interactive,
                verbose,
            } => {
                ContinueCommand::execute(
                    get_default_api_client()?,
                    interactive.then_some(picker),
                    verbose,
                )
                .await?
            }

            List(list) => {
                if let Some(arguments::Entity::Profile { json }) = &list.entity {
                    ProfilesListCommand::execute(
                        &server,
                        resolved_profile.as_deref(),
                        list.json || *json,
                        args.proxy.clone(),
                        cache_options,
                    )
                    .await?;
                } else {
                    ListCommand::execute(get_default_api_client()?, list).await?
                }
            }

            Current | Running => {
                RunningTimeEntryCommand::execute(get_default_api_client()?).await?
            }

            Start { interactive, entry } => {
                StartCommand::execute(get_default_api_client()?, picker, entry, interactive).await?
            }

            Log {
                duration,
                start,
                entry,
            } => {
                let log =
                    LogCommand::new(entry, &duration, start.as_deref(), jiff::Timestamp::now())?;
                log.execute(get_default_api_client()?).await?
            }

            Project(ProjectCommand::List(list)) => {
                ListCommand::execute(get_default_api_client()?, list.into_project_list()).await?
            }
            Project(ProjectCommand::Create(args)) | CreateProject(args) => {
                CreateProjectCommand::execute(get_default_api_client()?, args.name, args.color)
                    .await?
            }
            Project(ProjectCommand::Rename(args)) | RenameProject(args) => {
                RenameProjectCommand::execute(
                    get_default_api_client()?,
                    args.old_name,
                    args.new_name,
                )
                .await?
            }
            Project(ProjectCommand::Delete(args)) | DeleteProject(args) => {
                DeleteProjectCommand::execute(get_default_api_client()?, args.name).await?
            }

            Tag(TagCommand::List(list)) => {
                ListCommand::execute(get_default_api_client()?, list.into_tag_list()).await?
            }
            Tag(TagCommand::Create(args)) | CreateTag(args) => {
                CreateTagCommand::execute(get_default_api_client()?, args.name).await?
            }
            Tag(TagCommand::Rename(args)) | RenameTag(args) => {
                RenameTagCommand::execute(get_default_api_client()?, args.old_name, args.new_name)
                    .await?
            }
            Tag(TagCommand::Delete(args)) | DeleteTag(args) => {
                DeleteTagCommand::execute(get_default_api_client()?, args.name).await?
            }

            Edit {
                id,
                description,
                project,
                tags,
                start_time,
                stop_time,
            } => {
                EditCommand::execute(
                    get_default_api_client()?,
                    id,
                    description,
                    project,
                    tags,
                    start_time,
                    stop_time,
                )
                .await?
            }

            Delete { id } => DeleteCommand::execute(get_default_api_client()?, id).await?,

            Auth { api_token } => {
                let api_token = match api_token {
                    Some(token) => token,
                    None => match rpassword::prompt_password("API token: ") {
                        Ok(token) => token,
                        Err(error) => return Err(Box::new(error)),
                    },
                };
                let credentials = Credentials { api_token };
                let api_client = V9ApiClient::from_credentials(&server, credentials, args.proxy)?;
                AuthenticationCommand::execute(
                    io::stdout(),
                    api_client,
                    get_storage(&server, resolved_profile.as_deref())?,
                )
                .await?;
                credentials::add_profile(
                    &server,
                    resolved_profile
                        .as_deref()
                        .unwrap_or(credentials::DEFAULT_PROFILE),
                )?
            }

            Logout => {
                let profile_name = resolved_profile
                    .as_deref()
                    .unwrap_or(credentials::DEFAULT_PROFILE);
                // Clearing a missing token is idempotent, but a real keyring
                // error must not silently unregister a still-stored credential.
                let storage = get_storage(&server, resolved_profile.as_deref())?;
                let previous = storage.read().ok();
                storage.clear()?;
                if let Some(credentials) = previous {
                    MetadataCache::new(server.base_url(), &credentials.api_token, cache_options)
                        .clear()
                        .await
                        .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;
                }
                credentials::remove_profile(&server, profile_name)?;
                println!("Successfully logged out from profile: {}", profile_name);
            }

            Config {
                delete,
                cmd,
                edit,
                path,
                verbose,
            } => match cmd {
                Some(ConfigSubCommand::Init { source }) => {
                    config::init::ConfigInitCommand::execute(edit, source.as_deref()).await?;
                }
                Some(ConfigSubCommand::List {
                    verbose: list_verbose,
                    json,
                }) => {
                    config::list::ConfigListCommand::execute(verbose || list_verbose, json)?;
                }
                Some(ConfigSubCommand::Active {
                    verbose: active_verbose,
                }) => {
                    config::active::ConfigActiveCommand::execute(verbose || active_verbose).await?;
                }
                None => {
                    config::manage::ConfigManageCommand::execute(delete, edit, path, verbose)
                        .await?;
                }
            },
            Completions { shell } => {
                clap_complete::generate(
                    shell,
                    &mut CommandLineArguments::completion_command(),
                    env!("CARGO_PKG_NAME"),
                    &mut io::stdout(),
                );
            }
        },
    }

    Ok(())
}

fn resolve_profile(cli_profile: Option<&str>) -> ResultWithDefaultError<Option<String>> {
    resolve_profile_from(
        cli_profile.map(str::to_string),
        std::env::var("TOGGL_PROFILE").ok(),
        || match config::locate::locate_config_path() {
            Ok(path) => config::parser::get_profile_from_file(path),
            Err(err) if matches!(err.downcast_ref(), Some(error::ConfigError::FileNotFound)) => {
                Ok(None)
            }
            Err(err) => Err(err),
        },
    )
}

fn resolve_profile_from(
    cli_profile: Option<String>,
    env_profile: Option<String>,
    config_profile: impl FnOnce() -> ResultWithDefaultError<Option<String>>,
) -> ResultWithDefaultError<Option<String>> {
    fn normalize(profile: Option<String>) -> Option<String> {
        profile
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
    }
    // Do not read configuration (or execute templates) when already overridden.
    if let Some(profile) = normalize(cli_profile).or_else(|| normalize(env_profile)) {
        return Ok(Some(profile));
    }
    Ok(normalize(config_profile()?))
}

fn get_api_client(
    server: &Server,
    proxy: Option<String>,
    profile: Option<&str>,
    cache_options: CacheOptions,
) -> ResultWithDefaultError<V9ApiClient> {
    let credentials_storage = get_storage(server, profile)?;
    match credentials_storage.read() {
        Ok(credentials) => {
            V9ApiClient::with_cache_options(server, credentials, proxy, cache_options)
        }
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_profile_takes_priority_over_environment_and_config() {
        assert_eq!(
            resolve_profile_from(Some("cli".to_string()), Some("env".to_string()), || panic!(
                "explicit profiles must not read configuration"
            ))
            .unwrap(),
            Some("cli".to_string())
        );
    }

    #[test]
    fn config_profile_is_used_only_without_an_override() {
        assert_eq!(
            resolve_profile_from(None, None, || Ok(Some(" config ".into()))).unwrap(),
            Some("config".into())
        );
        assert_eq!(resolve_profile_from(None, None, || Ok(None)).unwrap(), None);
        assert!(
            resolve_profile_from(None, None, || Err(Box::new(std::io::Error::other(
                "bad config"
            ))))
            .is_err()
        );
    }

    #[test]
    fn empty_profile_values_are_ignored() {
        assert_eq!(
            resolve_profile_from(None, Some(String::new()), || Ok(Some("   ".to_string())))
                .unwrap(),
            None
        );
        assert_eq!(
            resolve_profile_from(None, Some(" work ".to_string()), || panic!(
                "environment overrides config"
            ))
            .unwrap(),
            Some("work".to_string())
        );
    }
}

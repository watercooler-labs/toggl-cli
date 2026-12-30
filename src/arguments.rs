use std::path::PathBuf;

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;
use jiff::civil::Date;

const CONFIG_VERBOSE_HELP: &str = "Show which directory defines the configuration (on stderr)";

const LIST_HELP: &str = "\
Time entries appear in the order returned by Toggl, with relative start times.
Use --verbose for local start and stop times and the ID you can pass to
'toggl continue <ID>', 'toggl edit <ID>' or 'toggl delete <ID>'.

Date filters apply only to time entries and use the entry's start date.
Put the flags before the optional 'time-entry' subcommand.

--since alone includes today (UTC). --until alone includes the named day.
With both flags, the end date is excluded. For one day, set --until to the following day:
  toggl list --since 2026-12-09 --until 2026-12-10 time-entry

Use --json for machine-readable timestamps in UTC.";

fn parse_list_date(value: &str) -> Result<Date, &'static str> {
    Date::strptime("%F", value).map_err(|_| "expected a valid date (YYYY-MM-DD)")
}

#[derive(Debug, Parser)]
#[command(
    name = "toggl",
    version,
    propagate_version = true,
    about = "Track time with Toggl. Without a command, show the running time entry."
)]
pub struct CommandLineArguments {
    #[command(subcommand)]
    pub cmd: Option<Command>,

    /// Change directory before running the command
    #[arg(short = 'C')]
    pub directory: Option<PathBuf>,

    /// Use custom proxy
    #[arg(long)]
    pub proxy: Option<String>,

    /// Use fzf instead of the default picker
    #[arg(long)]
    pub fzf: bool,

    /// Profile name for API token (e.g. 'work', 'personal')
    #[arg(long, global = true)]
    pub profile: Option<String>,

    /// Refresh metadata once per resource during this invocation
    #[arg(long, global = true, conflicts_with = "no_cache")]
    pub refresh: bool,

    /// Bypass metadata cache reads and fills (writes still invalidate old data)
    #[arg(long, global = true)]
    pub no_cache: bool,

    /// Maximum metadata age in seconds; expires up to 20% earlier; 0 disables caching
    #[arg(long, global = true, default_value_t = crate::api::cache::DEFAULT_TTL_SECS)]
    pub cache_ttl: u64,
}

impl CommandLineArguments {
    pub fn completion_command() -> clap::Command {
        // clap_complete walks even hidden subcommands. Only offer the public
        // command tree, not the flat spellings kept for existing scripts.
        let cli = Self::command();
        clap::Command::new(env!("CARGO_PKG_NAME"))
            .version(env!("CARGO_PKG_VERSION"))
            .propagate_version(true)
            .args(cli.get_arguments().cloned())
            .subcommands(cli.get_subcommands().filter(|c| !c.is_hide_set()).cloned())
    }
}

#[derive(Debug, Default, clap::Args)]
pub struct EntryArgs {
    /// Description of the time entry
    pub description: Option<String>,
    /// Exact name of the project you want the time entry to be associated with
    #[arg(short, long)]
    pub project: Option<String>,
    /// Space separated list of tags to associate with the time entry, e.g. 'tag1 tag2 tag3'
    #[arg(short, long, num_args = 0..)]
    pub tags: Option<Vec<String>>,
    /// Exact name of the task you want the time entry to be associated with, requires --project
    #[arg(long, requires = "project")]
    pub task: Option<String>,
    /// Mark the time entry as billable
    #[arg(short, long)]
    pub billable: bool,
}

#[derive(Debug, Default, clap::Args)]
pub struct ListArgs {
    /// Limit results (default: all returned by Toggl; ignored for profiles)
    #[arg(short, long)]
    pub number: Option<usize>,
    /// Output in JSON format
    #[arg(short, long)]
    pub json: bool,
    /// Show local start and stop times and IDs for time entries
    #[arg(short, long)]
    pub verbose: bool,
    /// Include time entries starting on or after this date (through today UTC if used alone)
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = parse_list_date)]
    pub since: Option<Date>,
    /// End date for time entries (inclusive alone, exclusive with --since)
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = parse_list_date)]
    pub until: Option<Date>,
    #[command(subcommand)]
    pub entity: Option<Entity>,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Manage metadata cached for the selected account
    Cache {
        #[command(subcommand)]
        command: CacheCommand,
    },
    /// Show the running time entry (default)
    Current,
    /// List time entries unless another resource is specified
    #[command(after_help = LIST_HELP)]
    List(ListArgs),
    /// Show the running time entry (same as 'current')
    Running,
    /// Stop the running time entry
    Stop,
    /// Issue a raw request against the Toggl API and print the JSON response
    Api {
        /// API path, e.g. /me/time_entries/current, or an absolute URL on the selected server
        path: String,
        /// HTTP method (GET, POST, PUT, PATCH, DELETE)
        #[arg(short = 'X', long, default_value = "GET")]
        method: String,
        /// Add a string parameter in key=value format
        #[arg(short = 'f', long, num_args = 1..)]
        raw_field: Vec<String>,
        /// Add a typed parameter in key=value format (numbers, booleans, null; use '@<path>' or '@-' to read the value from file or stdin)
        #[arg(short = 'F', long, num_args = 1..)]
        field: Vec<String>,
        /// Raw JSON request body from a file, or '-' for stdin
        #[arg(short, long)]
        input: Option<String>,
    },
    /// Authenticate with the Toggl API. Find your API token at https://track.toggl.com/profile#api-token
    ///
    /// Set TOGGL_API_URL to use another Toggl-compatible server, e.g. https://track.example.com/api/v9.
    Auth {
        /// API token (omit to be prompted)
        api_token: Option<String>,
    },
    /// Clear the selected profile's stored token and cached metadata
    ///
    /// Without --profile, check TOGGL_PROFILE, then the directory configuration.
    /// If neither selects a profile, use the 'default' profile.
    ///
    /// If the token comes from TOGGL_API_TOKEN, unset it instead of logging out.
    Logout,
    /// Start a time entry using configured defaults (use -i for interactive mode)
    Start {
        /// Prompt for project or task selection and billable status as needed
        #[arg(short, long)]
        interactive: bool,
        #[command(flatten)]
        entry: EntryArgs,
    },
    /// Log a completed time entry without interrupting the running timer
    Log {
        /// Time spent, e.g. 30m or 1h15m (positive, whole seconds)
        #[arg(short, long)]
        duration: String,
        /// Start at a negative offset (e.g. -2h) or RFC3339 timestamp; omit to end now
        #[arg(long, allow_hyphen_values = true)]
        start: Option<String>,
        #[command(flatten)]
        entry: EntryArgs,
    },
    /// Resume a time entry by ID (default: the first stopped entry in your history)
    Continue {
        /// ID of a stopped time entry from 'toggl list -v'
        #[arg(
            conflicts_with_all = ["interactive", "verbose"],
            value_parser = clap::value_parser!(i64).range(1..)
        )]
        id: Option<i64>,
        /// Pick an entry by duration, description and relative start time
        #[arg(short, long)]
        interactive: bool,
        /// Show local start and stop times and entry IDs in the picker (requires --interactive)
        #[arg(short, long, requires = "interactive")]
        verbose: bool,
    },
    /// List, create, rename or delete projects
    #[command(subcommand)]
    Project(ProjectCommand),
    /// List, create, rename or delete tags in the default workspace
    #[command(subcommand)]
    Tag(TagCommand),
    // Keep the original spellings and their arguments usable in scripts.
    #[command(hide = true)]
    CreateProject(CreateProjectArgs),
    #[command(hide = true)]
    DeleteProject(DeleteProjectArgs),
    #[command(hide = true)]
    RenameProject(RenameProjectArgs),
    #[command(hide = true)]
    CreateTag(CreateTagArgs),
    #[command(hide = true)]
    DeleteTag(DeleteTagArgs),
    #[command(hide = true)]
    RenameTag(RenameTagArgs),
    /// Edit a time entry (without edit flags, open $VISUAL, $EDITOR, or vim)
    Edit {
        /// ID from 'toggl list -v' (default: the running entry, otherwise the latest stopped entry)
        id: Option<i64>,
        /// New description
        #[arg(short, long)]
        description: Option<String>,
        /// New project name (use empty string "" to remove project)
        #[arg(short, long)]
        project: Option<String>,
        /// New space-separated list of tags (use empty string "" to clear tags)
        #[arg(short, long, num_args = 0..)]
        tags: Option<Vec<String>>,
        /// New start time as an RFC3339 timestamp, e.g. 2026-05-11T07:39:45Z
        #[arg(long)]
        start_time: Option<String>,
        /// New stop time as an RFC3339 timestamp (use empty string "" to mark the entry running again)
        #[arg(long)]
        stop_time: Option<String>,
    },
    /// Delete a time entry by ID
    Delete {
        /// Time entry ID from 'toggl list -v'
        id: i64,
    },
    /// Show or manage the auto-tracking configuration for this directory
    ///
    /// With no arguments, show the nearest configuration as resolved TOML
    /// and mark the active block. Use 'toggl config active' to show only
    /// that block.
    Config {
        /// Edit the configuration file using $VISUAL, $EDITOR, or vim, in that order
        #[arg(short, long)]
        edit: bool,
        /// Delete the configuration file
        #[arg(short, long)]
        delete: bool,
        /// Print the path of the configuration file
        #[arg(short, long)]
        path: bool,
        #[arg(short, long, help = CONFIG_VERBOSE_HELP)]
        verbose: bool,
        #[command(subcommand)]
        cmd: Option<ConfigSubCommand>,
    },
    /// Create tab-completion scripts
    Completions {
        /// Shell to generate completions for
        #[arg(short, long, value_enum, default_value = "bash", ignore_case = true)]
        shell: Shell,
    },
}

#[derive(Debug, Subcommand)]
pub enum ProjectCommand {
    /// List projects (same as 'toggl list project')
    List(ResourceListArgs),
    Create(CreateProjectArgs),
    Rename(RenameProjectArgs),
    Delete(DeleteProjectArgs),
}

#[derive(Debug, Subcommand)]
pub enum TagCommand {
    /// List tags (same as 'toggl list tag')
    List(ResourceListArgs),
    Create(CreateTagArgs),
    Rename(RenameTagArgs),
    Delete(DeleteTagArgs),
}

#[derive(Debug, clap::Args)]
pub struct ResourceListArgs {
    /// Limit results (default: all returned by Toggl)
    #[arg(short, long)]
    number: Option<usize>,
    /// Output in JSON format
    #[arg(short, long)]
    json: bool,
}

impl ResourceListArgs {
    pub fn into_project_list(self) -> ListArgs {
        ListArgs {
            number: self.number,
            entity: Some(Entity::Project { json: self.json }),
            ..ListArgs::default()
        }
    }

    pub fn into_tag_list(self) -> ListArgs {
        ListArgs {
            number: self.number,
            entity: Some(Entity::Tag { json: self.json }),
            ..ListArgs::default()
        }
    }
}

/// Create a project in the default workspace
#[derive(Debug, clap::Args)]
pub struct CreateProjectArgs {
    /// Name of the project to create
    pub name: String,
    /// Hex color for the project (e.g. #06aaf5)
    #[arg(short, long, default_value = "#06aaf5")]
    pub color: String,
}

/// Rename a project by its exact name
#[derive(Debug, clap::Args)]
pub struct RenameProjectArgs {
    /// Current name of the project
    pub old_name: String,
    /// New name for the project
    pub new_name: String,
}

/// Delete a project by its exact name
#[derive(Debug, clap::Args)]
pub struct DeleteProjectArgs {
    /// Name of the project to delete
    pub name: String,
}

/// Create a tag in the default workspace
#[derive(Debug, clap::Args)]
pub struct CreateTagArgs {
    /// Name of the tag to create
    pub name: String,
}

/// Rename a tag in the default workspace
#[derive(Debug, clap::Args)]
pub struct RenameTagArgs {
    /// Current name of the tag
    pub old_name: String,
    /// New name for the tag
    pub new_name: String,
}

/// Delete a tag from the default workspace
#[derive(Debug, clap::Args)]
pub struct DeleteTagArgs {
    /// Name of the tag to delete
    pub name: String,
}

#[derive(Debug, Subcommand)]
pub enum CacheCommand {
    /// Clear metadata for the selected account without contacting Toggl
    Clear,
}

#[derive(Debug, Subcommand)]
pub enum Entity {
    /// List projects
    Project {
        /// Output in JSON format
        #[arg(short, long)]
        json: bool,
    },
    /// List time entries (default)
    #[command(after_help = LIST_HELP)]
    TimeEntry {
        /// Output in JSON format
        #[arg(short, long)]
        json: bool,
        /// Show local start and stop times and entry IDs
        #[arg(short, long)]
        verbose: bool,
    },
    /// List tags in the default workspace
    Tag {
        /// Output in JSON format
        #[arg(short, long)]
        json: bool,
    },
    /// List tasks across projects
    Task {
        /// Output in JSON format
        #[arg(short, long)]
        json: bool,
        /// Only list tasks belonging to this project
        #[arg(short, long)]
        project: Option<String>,
    },
    /// List all stored profiles
    Profile {
        /// Output in JSON format
        #[arg(short, long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ConfigSubCommand {
    /// Give this directory its own configuration.
    ///
    /// Existing configurations in this directory or its parents are left untouched.
    Init {
        /// Copy a TOML file without expanding macros [env: TOGGL_CONFIG_TEMPLATE]
        ///
        /// --source takes priority and may be relative. The environment variable
        /// must be an absolute path. If unset or empty, the built-in template is used.
        #[arg(short, long, value_name = "FILE")]
        source: Option<PathBuf>,
    },
    /// List directories with their own configuration.
    ///
    /// A star marks the current source, which may be a parent directory.
    /// Listing does not read configuration files or run templates.
    List {
        /// Show each file path below its directory and the source note on stderr
        #[arg(short, long)]
        verbose: bool,
        /// Output directories, absolute file paths and current source flags as JSON
        #[arg(short, long)]
        json: bool,
    },
    /// Show the active configuration block for this directory as resolved TOML.
    ///
    /// The default block applies outside Git repositories and when no
    /// branch filter matches.
    Active {
        #[arg(short, long, help = CONFIG_VERBOSE_HELP)]
        verbose: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_global_for_auth_logout_and_nested_commands() {
        for args in [
            vec!["toggl", "--profile", "work", "auth"],
            vec!["toggl", "auth", "--profile", "work"],
            vec!["toggl", "logout", "--profile", "work"],
            vec!["toggl", "list", "profile", "--profile", "work", "--json"],
        ] {
            let parsed = CommandLineArguments::try_parse_from(args).unwrap();
            assert_eq!(parsed.profile.as_deref(), Some("work"));
        }
    }

    #[test]
    fn cache_controls_are_global_and_conflicting_modes_are_rejected() {
        for args in [
            vec!["toggl", "--refresh", "list", "project"],
            vec!["toggl", "list", "project", "--refresh"],
        ] {
            assert!(CommandLineArguments::try_parse_from(args).unwrap().refresh);
        }
        let args =
            CommandLineArguments::try_parse_from(["toggl", "current", "--cache-ttl", "0"]).unwrap();
        assert_eq!(args.cache_ttl, 0);
        assert!(
            CommandLineArguments::try_parse_from(["toggl", "current", "--refresh", "--no-cache"])
                .is_err()
        );
        assert!(CommandLineArguments::try_parse_from(["toggl", "--cache-ttl", "-1"]).is_err());
        assert!(matches!(
            CommandLineArguments::try_parse_from(["toggl", "cache", "clear", "--profile", "work"])
                .unwrap()
                .cmd,
            Some(Command::Cache {
                command: CacheCommand::Clear
            })
        ));
    }

    #[test]
    fn grouped_and_flat_commands_require_the_same_names() {
        for resource in ["project", "tag"] {
            for action in ["create", "rename", "delete"] {
                let flat = format!("{action}-{resource}");
                for mut args in [vec!["toggl", resource, action], vec!["toggl", &flat]] {
                    if action == "rename" {
                        args.push("Old name");
                    }
                    let err = CommandLineArguments::try_parse_from(&args).unwrap_err();
                    assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
                    args.push("My name");
                    CommandLineArguments::try_parse_from(args).unwrap();
                }
            }
        }
    }

    #[test]
    fn project_create_preserves_color_options_and_default() {
        for mut args in [
            vec!["toggl", "project", "create"],
            vec!["toggl", "create-project"],
        ] {
            args.push("My Project");
            let check = |args: &[&str], color: &str| {
                let parsed = CommandLineArguments::try_parse_from(args).unwrap();
                let project = match parsed.cmd.unwrap() {
                    Command::Project(ProjectCommand::Create(p)) | Command::CreateProject(p) => p,
                    _ => panic!("expected project creation"),
                };
                assert_eq!(project.name, "My Project");
                assert_eq!(project.color, color);
            };
            check(&args, "#06aaf5");
            args.extend(["--color", "#123456"]);
            check(&args, "#123456");
        }
    }

    #[test]
    fn grouped_lists_preserve_limits_json_and_global_options() {
        for resource in ["project", "tag"] {
            let args = CommandLineArguments::try_parse_from([
                "toggl",
                resource,
                "--profile",
                "work",
                "list",
                "-n",
                "3",
                "--json",
                "--refresh",
            ])
            .unwrap();
            assert_eq!(args.profile.as_deref(), Some("work"));
            assert!(args.refresh);
            let list = match args.cmd.unwrap() {
                Command::Project(ProjectCommand::List(options)) => options.into_project_list(),
                Command::Tag(TagCommand::List(options)) => options.into_tag_list(),
                _ => panic!("expected a grouped list"),
            };
            assert_eq!(list.number, Some(3));
            assert!(matches!(
                (resource, list.entity),
                ("project", Some(Entity::Project { json: true }))
                    | ("tag", Some(Entity::Tag { json: true }))
            ));
            for flag in ["--verbose", "--since=2026-12-09", "--until=2026-12-10"] {
                let err = CommandLineArguments::try_parse_from(["toggl", resource, "list", flag])
                    .unwrap_err();
                assert_eq!(err.kind(), clap::error::ErrorKind::UnknownArgument);
            }
        }
    }

    #[test]
    fn continue_accepts_an_optional_id_instead_of_the_picker() {
        for (args, expected) in [
            (vec!["toggl", "continue"], None),
            (vec!["toggl", "continue", "4200000001"], Some(4_200_000_001)),
        ] {
            let parsed = CommandLineArguments::try_parse_from(args).unwrap();
            assert!(matches!(
                parsed.cmd,
                Some(Command::Continue {
                    id,
                    interactive: false,
                    verbose: false,
                }) if id == expected
            ));
        }
        for flag in ["-i", "--interactive", "-iv", "--verbose"] {
            let err = CommandLineArguments::try_parse_from(["toggl", "continue", "42", flag])
                .unwrap_err();
            assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
        }
        for id in ["0", "not-an-id", "9223372036854775808"] {
            assert!(CommandLineArguments::try_parse_from(["toggl", "continue", id]).is_err());
        }
    }

    #[test]
    fn verbose_continue_requires_interactive_selection() {
        for flags in [vec!["-iv"], vec!["--verbose", "--interactive"]] {
            let args = CommandLineArguments::try_parse_from(
                ["toggl", "continue"].into_iter().chain(flags),
            )
            .unwrap();
            assert!(matches!(
                args.cmd,
                Some(Command::Continue {
                    id: None,
                    interactive: true,
                    verbose: true
                })
            ));
        }
        let err =
            CommandLineArguments::try_parse_from(["toggl", "continue", "--verbose"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
        assert!(err.to_string().contains("--interactive"));
    }

    #[test]
    fn task_requires_a_project() {
        assert!(CommandLineArguments::try_parse_from(["toggl", "start", "--task", "dev"]).is_err());
        assert!(
            CommandLineArguments::try_parse_from([
                "toggl",
                "start",
                "--task",
                "dev",
                "--project",
                "app"
            ])
            .is_ok()
        );
    }

    #[test]
    fn tags_accept_multiple_values_and_repeated_flags() {
        let args = CommandLineArguments::try_parse_from([
            "toggl", "start", "entry", "--tags", "one", "two", "-t", "three",
        ])
        .unwrap();
        let Some(Command::Start {
            entry: EntryArgs {
                tags: Some(tags), ..
            },
            ..
        }) = args.cmd
        else {
            panic!()
        };
        assert_eq!(tags, ["one", "two", "three"]);
    }
}

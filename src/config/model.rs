use std::path::{Path, PathBuf};
use std::{env, fmt};

use colored::Colorize;
use serde::de::{self, Deserializer, MapAccess, Visitor};
use serde::{Deserialize, Serialize};
use toml_writer::{ToTomlKey, ToTomlValue, TomlKeyBuilder};

use crate::error::ConfigError;
use crate::models::{Entities, ResultWithDefaultError, TimeEntry};
use crate::utilities;

/// BranchConfig optionally determines workspace, description, project, task,
/// tags, billable status, and API token profile of a time entry.
/// The fields are optional, and if not specified, the default values will be
/// used. The string fields support templating, which will be replaced with live
/// values on deserialization.
///
/// `task` is looked up within `project` and is ignored if `project` is not set.
///
/// The templating syntax is `{{<field>}}`. The following fields are supported:
/// - `branch` -- the name of the current branch
/// - `base_dir` -- the directory registered with the config file
/// - `parent_base_dir` -- the base directory of the parent repository
/// - `current_dir` -- the current working directory
/// - `parent_dir` -- the parent directory of the current working directory
/// - `git_root` -- the root directory of the current repository
/// - `parent_git_root` -- the parent directory of the current git repository
/// - `$<shell_statement>` -- the output of the shell statement
///
/// The variables can be combined with other strings,
/// e.g. `{{parent_base_dir}}/{{base_dir}}`.
///
/// The variables can also be used in the middle of a string,
/// e.g. `Working on {{branch}} for {{base_dir}}`.
///
/// The `profile` field selects which stored API token to use (set up via
/// `toggl auth --profile <name>`). If omitted, the `default` profile is used.
///
/// Given the following configuration:
/// ```toml
/// ['my-.+']
/// profile = "work"
/// workspace = "Default"
/// description = "Working on {{branch}} for {{base_dir}}"
/// project = "Default"
/// task = "Development"
/// tags = ["{{branch}}", "{{$ date +\"%Y\"}}"]
/// billable = true
/// ```
///
/// and the following shell state:
/// ```bash
/// $ git rev-parse --show-toplevel
/// /Users/username/Projects/project
/// $ pwd
/// /Users/username/Projects/project/foo
/// $ git rev-parse --abbrev-ref HEAD
/// my-feature
/// $ date +'%Y'
/// 2023
/// ```
///
/// the following time entry will be created using the "work" API token:
/// ```json
/// {
///  "workspace": "Default",
///  "description": "Working on my-feature for project",
///  "project": "Default",
///  "task": "Development",
///  "tags": ["my-feature", "2023"],
///  "billable": true
/// }
/// ```
#[derive(Debug, Serialize, Clone, Default)]
pub struct BranchConfig {
    pub workspace: Option<String>,
    pub description: Option<String>,
    pub project: Option<String>,
    pub task: Option<String>,
    pub tags: Option<Vec<String>>,
    pub billable: bool,
    pub profile: Option<String>,
}

#[derive(Debug, Serialize, Clone, Default)]
pub struct TrackConfig {
    default: BranchConfig,
    configs: Vec<(String, BranchConfig)>,
    // Resolve once alongside the templates. None selects the default block.
    #[serde(skip)]
    active_index: Option<usize>,
}

const DEFAULT_PATTERN: &str = "*";
const WORKSPACE: &str = "workspace";
const DESCRIPTION: &str = "description";
const PROJECT: &str = "project";
const TASK: &str = "task";
const TAGS: &str = "tags";
const BILLABLE: &str = "billable";
const PROFILE: &str = "profile";

const FIELDS: &[&str] = &[
    WORKSPACE,
    DESCRIPTION,
    PROJECT,
    TASK,
    TAGS,
    BILLABLE,
    PROFILE,
];

impl<'de> Deserialize<'de> for BranchConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct BranchConfigVisitor {
            base_dir: PathBuf,
        }

        impl<'de> Visitor<'de> for BranchConfigVisitor {
            type Value = BranchConfig;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("struct BranchConfig")
            }

            fn visit_map<V>(self, mut map: V) -> Result<Self::Value, V::Error>
            where
                V: MapAccess<'de>,
            {
                let process_template = |value: String| process_config_value(&self.base_dir, value);

                let mut workspace: Option<String> = None;
                let mut description: Option<String> = None;
                let mut project: Option<String> = None;
                let mut task: Option<String> = None;
                let mut tags: Option<Vec<String>> = None;
                let mut billable: Option<bool> = None;
                let mut profile: Option<String> = None;
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        WORKSPACE => {
                            workspace = Some(
                                process_template(map.next_value()?).map_err(de::Error::custom)?,
                            );
                        }
                        DESCRIPTION => {
                            description = Some(
                                process_template(map.next_value()?).map_err(de::Error::custom)?,
                            );
                        }
                        PROJECT => {
                            project = Some(
                                process_template(map.next_value()?).map_err(de::Error::custom)?,
                            );
                        }
                        TASK => {
                            task = Some(
                                process_template(map.next_value()?).map_err(de::Error::custom)?,
                            );
                        }
                        TAGS => {
                            let values: Vec<String> = map.next_value()?;
                            tags = Some(
                                values
                                    .into_iter()
                                    .map(process_template)
                                    .collect::<ResultWithDefaultError<Vec<_>>>()
                                    .map_err(de::Error::custom)?,
                            );
                        }
                        BILLABLE => {
                            billable = Some(map.next_value()?);
                        }
                        PROFILE => {
                            profile = map.next_value()?;
                        }
                        _ => {
                            return Err(de::Error::unknown_field(&key, FIELDS));
                        }
                    }
                }
                Ok(BranchConfig {
                    workspace,
                    description,
                    project,
                    task,
                    tags,
                    billable: billable.unwrap_or(false),
                    profile,
                })
            }
        }

        deserializer.deserialize_struct(
            "BranchConfig",
            FIELDS,
            BranchConfigVisitor {
                base_dir: super::locate::locate_tracked_path()
                    .or_else(|_| std::env::current_dir())
                    .map_err(de::Error::custom)?,
            },
        )
    }
}

impl fmt::Display for BranchConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn field(
            f: &mut fmt::Formatter<'_>,
            name: &str,
            value: Option<&impl ToTomlValue>,
        ) -> fmt::Result {
            if let Some(value) = value {
                writeln!(f, "{} = {}", name.green(), value.to_toml_value())?;
            } else if matches!(name, WORKSPACE | PROFILE) {
                // A literal workspace named "default" is not the account default.
                writeln!(f, "# {} = {}", name.green(), "\"default\"".purple())?;
            }
            Ok(())
        }

        field(f, WORKSPACE, self.workspace.as_ref())?;
        field(f, DESCRIPTION, self.description.as_ref())?;
        field(f, PROJECT, self.project.as_ref())?;
        field(f, TASK, self.task.as_ref())?;
        field(f, TAGS, self.tags.as_ref())?;
        field(f, BILLABLE, Some(&self.billable))?;
        field(f, PROFILE, self.profile.as_ref())
    }
}

pub(super) struct ConfigBlock<'a> {
    pattern: &'a str,
    settings: &'a BranchConfig,
    active: bool,
}

impl fmt::Display for ConfigBlock<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Prefer literal keys for regexes so backslashes stay readable.
        let key = TomlKeyBuilder::new(self.pattern);
        let key = key
            .as_unquoted()
            .or_else(|| key.as_literal())
            .unwrap_or_else(|| key.as_basic())
            .to_toml_key();
        let header = format!("[{key}]");
        let header = if self.pattern == DEFAULT_PATTERN {
            header.purple().bold()
        } else {
            header.blue().bold()
        };
        let comment = match (self.pattern == DEFAULT_PATTERN, self.active) {
            (true, true) => " # active (default)".green().bold(),
            (true, false) => " # default".purple(),
            (false, true) => " # active".green().bold(),
            (false, false) => "".normal(),
        };
        write!(f, "{header}{comment}\n{}", self.settings)
    }
}

impl fmt::Display for TrackConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.block(None))?;
        for index in 0..self.configs.len() {
            write!(f, "\n{}", self.block(Some(index)))?;
        }
        Ok(())
    }
}

impl<'de> Deserialize<'de> for TrackConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct TrackConfigVisitor;

        impl<'de> Visitor<'de> for TrackConfigVisitor {
            type Value = TrackConfig;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("struct TrackConfig")
            }

            fn visit_map<V>(self, mut map: V) -> Result<Self::Value, V::Error>
            where
                V: MapAccess<'de>,
            {
                let mut default: Option<BranchConfig> = None;
                let mut configs: Vec<(String, BranchConfig)> = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        DEFAULT_PATTERN => {
                            default = Some(map.next_value()?);
                        }
                        _ => {
                            configs.push((key, map.next_value()?));
                        }
                    }
                }
                let dir = env::current_dir().map_err(de::Error::custom)?;
                let branch = utilities::get_git_branch_for_dir(&dir);
                let active_index = TrackConfig::matching_index(&configs, branch.as_deref())
                    .map_err(de::Error::custom)?;
                Ok(TrackConfig {
                    default: default.unwrap_or_default(),
                    configs,
                    active_index,
                })
            }
        }

        const FIELDS: &[&str] = &["default", "branches"];

        deserializer.deserialize_struct("TrackConfig", FIELDS, TrackConfigVisitor)
    }
}

enum Macro {
    Branch,
    BaseDir,
    ParentBaseDir,
    CurrentDir,
    ParentDir,
    GitRoot,
    ParentGitRoot,
    Shell(String),
}

fn resolve_token_to_macro(token: &str) -> Option<Macro> {
    match token {
        "branch" => Some(Macro::Branch),
        "base_dir" => Some(Macro::BaseDir),
        "parent_base_dir" => Some(Macro::ParentBaseDir),
        "current_dir" => Some(Macro::CurrentDir),
        "parent_dir" => Some(Macro::ParentDir),
        "git_root" => Some(Macro::GitRoot),
        "parent_git_root" => Some(Macro::ParentGitRoot),
        _ => {
            if token.starts_with('$') {
                let command = token.trim_start_matches('$').trim();
                Some(Macro::Shell(command.to_string()))
            } else {
                None
            }
        }
    }
}

fn resolve_macro(base_dir: &Path, instruction: Macro) -> ResultWithDefaultError<String> {
    match instruction {
        Macro::Branch => {
            let output = std::process::Command::new("git")
                .arg("rev-parse")
                .arg("--abbrev-ref")
                .arg("HEAD")
                .output()
                .expect("Failed to resolve branch");
            Ok(String::from_utf8(output.stdout)
                .expect("Failed to convert branch name to string. This should never happen.")
                .trim()
                .to_string())
        }
        Macro::BaseDir => Ok(base_dir
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .trim()
            .to_string()),
        Macro::ParentBaseDir => {
            let parent_dir = base_dir
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            Ok(parent_dir)
        }
        Macro::CurrentDir => {
            let output = env::current_dir().expect("Failed to get current directory");
            Ok(output.file_name().unwrap().to_str().unwrap().to_string())
        }
        Macro::ParentDir => {
            let current_dir = env::current_dir().expect("Failed to get current directory");
            let parent_dir_path = current_dir.parent().unwrap().to_path_buf();
            Ok(parent_dir_path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_string())
        }
        Macro::GitRoot => {
            let output = std::process::Command::new("git")
                .arg("rev-parse")
                .arg("--show-toplevel")
                .output();

            match output {
                Ok(output) => {
                    if !output.status.success() {
                        return Err(Box::new(std::io::Error::other(
                            "Failed to resolve git root",
                        )));
                    }
                    let git_root = PathBuf::from(
                        String::from_utf8(output.stdout)
                            .map(|s| s.trim().to_string())
                            .expect(
                                "Failed to convert git root to string. This should never happen.",
                            ),
                    );

                    // Check if we are in a git worktree
                    // If so, we need to get the root of the main repository
                    let git_dir = git_root.join(".git");
                    if git_dir.is_file() {
                        let git_dir = std::fs::read_to_string(git_dir)
                            .expect("Failed to read git directory. No git root maybe?");

                        let git_dir = git_dir
                            .split(':')
                            .nth(1)
                            .expect("Failed to resolve git worktree root")
                            .trim();

                        let git_root = std::fs::canonicalize(git_dir)
                            .expect("Failed to canonicalize Git root directory");

                        // git_root stores the path to the main repository in the following format
                        // gitdir: /path/to/main/repo/.git/worktrees/<worktree_name>
                        // We need to extract the name to the main repository `repo`
                        return Ok(git_root
                            .parent()
                            .unwrap()
                            .parent()
                            .unwrap()
                            .parent()
                            .unwrap()
                            .file_name()
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .trim()
                            .to_string());
                    }

                    Ok(git_root
                        .file_name()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .trim()
                        .to_string())
                }
                Err(err) => Err(Box::new(err)),
            }
        }
        Macro::ParentGitRoot => {
            let output = std::process::Command::new("git")
                .arg("rev-parse")
                .arg("--show-toplevel")
                .output();

            match output {
                Ok(output) => {
                    if !output.status.success() {
                        return Err(Box::new(std::io::Error::other(
                            "Failed to resolve git root",
                        )));
                    }
                    let git_root = PathBuf::from(
                        String::from_utf8(output.stdout)
                            .expect("Failed to convert git root to string. Not in a git root?"),
                    );
                    Ok(git_root
                        .parent()
                        .unwrap()
                        .file_name()
                        .unwrap()
                        .to_str()
                        .unwrap()
                        .trim()
                        .to_string())
                }
                Err(err) => Err(Box::new(err)),
            }
        }
        Macro::Shell(command) => {
            let output = utilities::get_shell_cmd(&command).output();
            match output {
                Ok(output) => {
                    if !output.status.success() {
                        return Err(Box::new(ConfigError::ShellResolution(
                            command,
                            String::from_utf8(output.stderr).unwrap(),
                        )));
                    }
                    Ok(String::from_utf8(output.stdout)
                        .expect(
                            "Failed to convert shell output to string. This should never happen.",
                        )
                        .trim()
                        .to_string())
                }
                Err(e) => Err(Box::new(ConfigError::ShellResolution(
                    command,
                    e.to_string(),
                ))),
            }
        }
    }
}

fn resolve_token(base_dir: &Path, token: &str) -> ResultWithDefaultError<String> {
    match resolve_token_to_macro(token) {
        Some(macro_) => resolve_macro(base_dir, macro_),
        None => Err(Box::new(ConfigError::UnrecognizedMarco(token.to_string()))),
    }
}

fn process_config_value(base_dir: &Path, input: String) -> ResultWithDefaultError<String> {
    let mut result = String::new();
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if c == '{' && chars.peek() == Some(&'{') {
            chars.next();
            let mut token = String::new();
            while let Some(c) = chars.next() {
                if c == '}' && chars.peek() == Some(&'}') {
                    chars.next();
                    break;
                }
                token.push(c);
            }
            result.push_str(&resolve_token(base_dir, &token)?);
        } else {
            result.push(c);
        }
    }

    Ok(result)
}

#[cfg(test)]
mod tests;

impl TrackConfig {
    fn matching_index(
        configs: &[(String, BranchConfig)],
        branch: Option<&str>,
    ) -> Result<Option<usize>, regex::Error> {
        if let Some(branch) = branch {
            for (index, (pattern, _)) in configs.iter().enumerate() {
                if regex::Regex::new(pattern)?.is_match(branch) {
                    return Ok(Some(index));
                }
            }
        }
        Ok(None)
    }

    fn block(&self, index: Option<usize>) -> ConfigBlock<'_> {
        let (pattern, settings) = match index {
            Some(i) => {
                let (pattern, settings) = &self.configs[i];
                (pattern.as_str(), settings)
            }
            None => (DEFAULT_PATTERN, &self.default),
        };
        ConfigBlock {
            pattern,
            settings,
            active: index == self.active_index,
        }
    }

    pub(super) fn active_block(&self) -> ConfigBlock<'_> {
        self.block(self.active_index)
    }

    pub fn get_default_entry(&self, entities: Entities) -> ResultWithDefaultError<TimeEntry> {
        let config = self.active_block().settings;

        let project = config.project.clone().and_then(|name| {
            entities
                .projects
                .clone()
                .into_values()
                .find(|p| p.name == name)
        });

        // Task names are only unique within a project, so a task is only
        // resolved inside the configured project and ignored without one.
        let task = config.task.clone().and_then(|name| {
            let project_id = project.as_ref()?.id;
            entities
                .tasks
                .clone()
                .into_values()
                .find(|t| t.name == name && t.project.id == project_id)
        });

        let workspace_id = config.workspace.as_ref().map_or(
            // Default to -1 if workspace is not set
            Ok(-1),
            |name| {
                entities.workspace_id_for_name(name).ok_or_else(|| {
                    Box::new(ConfigError::WorkspaceNotFound(name.clone()))
                        as Box<dyn std::error::Error + Send>
                })
            },
        )?;

        let time_entry = TimeEntry {
            workspace_id,
            description: config.description.clone().unwrap_or_default(),
            billable: config.billable,
            tags: config.tags.clone().unwrap_or_default(),
            project,
            task,
            ..Default::default()
        };

        Ok(time_entry)
    }
}

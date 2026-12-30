use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose};
use colored::Colorize;

use crate::{error::ConfigError, models::ResultWithDefaultError};

pub(super) struct ConfigLocation {
    directory: PathBuf,
    pub(super) file: PathBuf,
    inherited: bool,
}

pub(super) fn find_config(config_root: &Path) -> ResultWithDefaultError<Option<ConfigLocation>> {
    let current = std::env::current_dir()
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    // Only UTF-8 paths can be registered, but a parent may still match.
    for directory in current.ancestors().filter_map(Path::to_str) {
        let file = get_encoded_config_path(config_root, directory);
        if file.exists() {
            return Ok(Some(ConfigLocation {
                directory: directory.into(),
                file,
                inherited: Path::new(directory) != current,
            }));
        }
    }
    Ok(None)
}

fn locate_config() -> ResultWithDefaultError<ConfigLocation> {
    find_config(&get_config_root())?.ok_or_else(|| Box::new(ConfigError::FileNotFound) as _)
}

pub fn locate_config_path() -> ResultWithDefaultError<PathBuf> {
    Ok(locate_config()?.file)
}

pub(super) fn locate_tracked_path() -> ResultWithDefaultError<PathBuf> {
    Ok(locate_config()?.directory)
}

pub(super) fn locate_config_for_display(verbose: bool) -> ResultWithDefaultError<PathBuf> {
    let location = locate_config()?;
    if verbose {
        location.show_source();
    }
    Ok(location.file)
}

impl ConfigLocation {
    pub(super) fn show_source(&self) {
        let label = if self.inherited {
            "# Configuration inherited from"
        } else {
            "# Configuration defined for"
        };
        let directory = self.directory.display();
        if io::stderr().is_terminal() {
            eprintln!("{} {}\n", label.dimmed(), directory.to_string().cyan());
        } else {
            eprintln!("{label} {directory}\n");
        }
    }
}

pub(super) fn get_config_path_for_current_dir() -> ResultWithDefaultError<PathBuf> {
    let path = std::env::current_dir()
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    let Some(directory) = path.to_str() else {
        return Err(Box::new(io::Error::other(
            "Cannot initialize configuration: the directory path is not valid UTF-8",
        )));
    };
    Ok(get_encoded_config_path(&get_config_root(), directory))
}

pub(super) fn get_config_root() -> PathBuf {
    directories::ProjectDirs::from("studio.watercooler", "labs", "toggl-cli")
        .unwrap()
        .config_local_dir()
        .to_path_buf()
}

fn get_encoded_config_path(config_root: &Path, path: &str) -> PathBuf {
    let encoded = general_purpose::STANDARD.encode(path);
    config_root.join(format!("{encoded}.toml"))
}

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use base64::{engine::general_purpose, Engine as _};
use colored::Colorize;

use crate::{error::ConfigError, models::ResultWithDefaultError};

struct ConfigLocation {
    directory: PathBuf,
    file: PathBuf,
    inherited: bool,
}

fn locate_config() -> ResultWithDefaultError<ConfigLocation> {
    let config_root = get_config_root();
    let current = std::env::current_dir()
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    for directory in current.ancestors() {
        let file = get_encoded_config_path(&config_root, directory);
        if file.exists() {
            return Ok(ConfigLocation {
                directory: directory.to_path_buf(),
                file,
                inherited: directory != current.as_path(),
            });
        }
    }
    Err(Box::new(ConfigError::FileNotFound))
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
        let label = if location.inherited {
            "# Configuration inherited from"
        } else {
            "# Configuration defined for"
        };
        let directory = location.directory.display();
        if io::stderr().is_terminal() {
            eprintln!("{} {}\n", label.dimmed(), directory.to_string().cyan());
        } else {
            eprintln!("{label} {directory}\n");
        }
    }
    Ok(location.file)
}

pub fn get_config_path_for_current_dir() -> ResultWithDefaultError<PathBuf> {
    let config_root = get_config_root();
    let path = std::env::current_dir().expect("failed to get current directory");
    Ok(get_encoded_config_path(&config_root, &path))
}

fn get_config_root() -> PathBuf {
    directories::ProjectDirs::from("studio.watercooler", "labs", "toggl-cli")
        .unwrap()
        .config_local_dir()
        .to_path_buf()
}

fn get_encoded_config_path(config_root: &Path, path: &Path) -> PathBuf {
    let encoded = general_purpose::STANDARD.encode(
        path.to_str()
            .expect("Could not convert path to string")
            .as_bytes(),
    );
    config_root.join(format!("{encoded}.toml"))
}

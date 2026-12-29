use std::path::{Path, PathBuf};
use std::{fs, io};

use base64::{engine::general_purpose, Engine as _};
use colored::Colorize;
use serde::Serialize;

use super::locate;
use crate::{models::ResultWithDefaultError, utilities};

#[derive(Serialize)]
struct TrackedDirectory {
    directory: String,
    config_path: PathBuf,
    current: bool,
}

pub struct ConfigListCommand;

impl ConfigListCommand {
    pub fn execute(verbose: bool, json: bool) -> ResultWithDefaultError<()> {
        let root = locate::get_config_root();
        let source = locate::find_config(&root)?;
        let entries = discover(&root, source.as_ref().map(|s| s.file.as_path()))
            .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;

        if verbose {
            if let Some(source) = source {
                source.show_source();
            }
        }
        if json {
            let output = serde_json::to_string_pretty(&entries)
                .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
            println!("{output}");
            return Ok(());
        }
        if entries.is_empty() {
            println!("No tracked directories. Run `toggl config init` to track this directory.");
        }
        for (index, entry) in entries.iter().enumerate() {
            if verbose && index > 0 {
                println!();
            }
            if entry.current {
                println!("* {}  # current source", entry.directory.green().bold());
            } else {
                println!("  {}", entry.directory.cyan());
            }
            if verbose {
                let file = utilities::simplify_config_path_for_display(&entry.config_path);
                println!("    {}", file.dimmed());
            }
        }
        Ok(())
    }
}

fn discover(root: &Path, source: Option<&Path>) -> io::Result<Vec<TrackedDirectory>> {
    let mut entries = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        let files = match fs::read_dir(&dir) {
            Ok(files) => files,
            Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(io::Error::other(format!(
                    "cannot list configurations in {}: {err}",
                    dir.display()
                )));
            }
        };
        for file in files {
            let file = file?;
            let kind = file.file_type()?;
            let path = file.path();
            if kind.is_dir() {
                pending.push(path);
                continue;
            }

            // Standard Base64 can contain '/', even immediately before '.toml'.
            // Decode the whole relative path, not just the final file stem.
            let relative = path.strip_prefix(root).unwrap().to_string_lossy();
            let Some(encoded) = relative.strip_suffix(".toml") else {
                continue;
            };
            if !(kind.is_file() || kind.is_symlink() && path.is_file()) {
                continue;
            }
            let Some(directory) = decode_directory(encoded) else {
                eprintln!(
                    "Warning: ignoring malformed configuration filename: {}",
                    path.display()
                );
                continue;
            };
            entries.push(TrackedDirectory {
                directory,
                current: source == Some(path.as_path()),
                config_path: path,
            });
        }
    }
    entries.sort_unstable_by(|a, b| a.directory.cmp(&b.directory));
    Ok(entries)
}

fn decode_directory(encoded: &str) -> Option<String> {
    #[cfg(windows)]
    let encoded = encoded.replace('\\', "/");
    let bytes = general_purpose::STANDARD.decode(encoded).ok()?;
    let directory = String::from_utf8(bytes).ok()?;
    (Path::new(&directory).is_absolute() && !directory.contains('\0')).then_some(directory)
}

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use colored::Colorize;

use crate::{models::ResultWithDefaultError, utilities};

pub struct ConfigInitCommand;

impl ConfigInitCommand {
    pub async fn execute(edit: bool) -> ResultWithDefaultError<()> {
        let path = super::locate::get_config_path_for_current_dir()?;
        let display_path = utilities::simplify_config_path_for_display(&path);
        match create_if_missing(&path) {
            Ok(true) => println!("{} {}", "Created config at".green().bold(), display_path),
            Ok(false) if edit => utilities::open_path_in_editor(path)?,
            Ok(false) => println!(
                "{} {}",
                "Config file already exists at".yellow(),
                display_path
            ),
            Err(err) => {
                return Err(Box::new(io::Error::other(format!(
                    "cannot create config {display_path}: {err}"
                ))));
            }
        }
        Ok(())
    }
}

fn create_if_missing(path: &Path) -> io::Result<bool> {
    fs::create_dir_all(path.parent().unwrap())?;
    // Check and create in one operation so concurrent initializations cannot
    // overwrite a configuration that was just created or edited.
    let mut file = match fs::File::create_new(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists && path.is_file() => {
            return Ok(false)
        }
        Err(err) => return Err(err),
    };
    file.write_all(include_bytes!("fixtures/default.toml"))?;
    Ok(true)
}

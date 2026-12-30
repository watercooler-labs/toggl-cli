use std::borrow::Cow;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use colored::Colorize;

use super::parser::read_template;
use crate::{models::ResultWithDefaultError, utilities};

const TEMPLATE_ENV: &str = "TOGGL_CONFIG_TEMPLATE";

pub struct ConfigInitCommand;

impl ConfigInitCommand {
    pub async fn execute(edit: bool, source: Option<&Path>) -> ResultWithDefaultError<()> {
        let path = super::locate::get_config_path_for_current_dir()?;
        let display_path = utilities::simplify_config_path_for_display(&path);
        let result = if path.is_file() {
            Ok(false)
        } else {
            let template = initial_contents(source)?;
            create_if_missing(&path, template.as_bytes())
        };
        match result {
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

fn initial_contents(source: Option<&Path>) -> ResultWithDefaultError<Cow<'static, str>> {
    if let Some(path) = source {
        return read_template(path).map(Cow::Owned);
    }
    let Some(value) = std::env::var_os(TEMPLATE_ENV).filter(|v| !v.is_empty()) else {
        return Ok(Cow::Borrowed(include_str!("fixtures/default.toml")));
    };

    // A persistent default must not pick up a repository's shell macros by accident.
    let path = Path::new(&value);
    if !path.is_absolute() {
        return Err(Box::new(io::Error::other(format!(
            "{TEMPLATE_ENV} must be an absolute path, got {}. Use --source for relative paths.",
            path.display()
        ))));
    }
    match read_template(path) {
        Ok(contents) => Ok(Cow::Owned(contents)),
        Err(err) => Err(Box::new(io::Error::other(format!("{TEMPLATE_ENV}: {err}")))),
    }
}

fn create_if_missing(path: &Path, template: &[u8]) -> io::Result<bool> {
    fs::create_dir_all(path.parent().unwrap())?;
    // Check and create in one operation so concurrent initializations cannot
    // overwrite a configuration that was just created or edited.
    let mut file = match fs::File::create_new(path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists && path.is_file() => {
            return Ok(false);
        }
        Err(err) => return Err(err),
    };
    file.write_all(template)?;
    Ok(true)
}

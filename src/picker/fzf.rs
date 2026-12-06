use crate::error::PickerError;
use crate::models::ResultWithDefaultError;
use crate::picker::{ItemPicker, PickableItem, PickableItemKey};
use std::io::{self, Write};
use std::process::{Command, Stdio};

pub struct FzfPicker;

fn format_as_fzf_input(items: &[PickableItem]) -> Result<String, PickerError> {
    let mut input = String::new();
    for (index, item) in items.iter().enumerate() {
        if item.formatted.contains('\0') {
            return Err(PickerError::Generic);
        }
        // A hidden ordinal keeps identical labels distinct. NUL framing preserves
        // whitespace (including newlines) without using the shared trim helper.
        input.push_str(&format!("{index}\t{}\0", item.formatted));
    }
    Ok(input)
}

fn fzf_command() -> Command {
    let mut command = Command::new("fzf");
    command.args([
        "--delimiter=\t",
        "--with-nth=2..",
        "--read0",
        "--print0",
        "--no-multi",
        "--ansi",
    ]);
    command
}

fn selection_from_output(
    status: Option<i32>,
    stdout: &[u8],
    items: &[PickableItem],
) -> Result<PickableItemKey, PickerError> {
    match status {
        Some(0) => {}
        // This follows zoxide's fzf cancellation handling.
        Some(128..=254) | None => return Err(PickerError::Cancelled),
        _ => return Err(PickerError::Generic),
    }

    let output = std::str::from_utf8(stdout).map_err(|_| PickerError::Generic)?;
    let record = output.strip_suffix('\0').ok_or(PickerError::Generic)?;
    if record.contains('\0') {
        return Err(PickerError::Generic);
    }
    let (index, _) = record.split_once('\t').ok_or(PickerError::Generic)?;
    if index.is_empty() || !index.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(PickerError::Generic);
    }
    let index = index.parse::<usize>().map_err(|_| PickerError::Generic)?;
    // fzf may strip ANSI escapes from the label; only the bounded ordinal is
    // authoritative, never the rendered text or an externally supplied item ID.
    items
        .get(index)
        .map(|item| item.key.clone())
        .ok_or(PickerError::Generic)
}

fn pick_with_command(
    command: &mut Command,
    items: &[PickableItem],
) -> Result<PickableItemKey, PickerError> {
    let input = format_as_fzf_input(items)?;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => PickerError::FzfNotInstalled,
            _ => PickerError::Generic,
        })?;

    let write_result = match child.stdin.take() {
        Some(mut stdin) => stdin.write_all(input.as_bytes()),
        None => Err(io::Error::other("Missing fzf stdin")),
    };
    // Always close stdin and reap the child, including early cancellation or a
    // broken pipe. A cancellation exit takes precedence over a write failure.
    let output = child.wait_with_output().map_err(|_| PickerError::Generic)?;
    let selected = selection_from_output(output.status.code(), &output.stdout, items)?;
    write_result.map_err(|_| PickerError::Generic)?;
    Ok(selected)
}

impl ItemPicker for FzfPicker {
    fn pick(&self, items: Vec<PickableItem>) -> ResultWithDefaultError<PickableItemKey> {
        pick_with_command(&mut fzf_command(), &items).map_err(|error| Box::new(error) as _)
    }
}

#[cfg(test)]
mod tests;

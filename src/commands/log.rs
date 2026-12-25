use super::new_entry::{directory_defaults, prepare_entry};
use crate::api::client::ApiClient;
use crate::arguments::EntryArgs;
use crate::models::{Entities, ResultWithDefaultError, TimeEntry};
use colored::Colorize;
use jiff::{SignedDuration, Timestamp};
use std::io;

pub struct LogCommand {
    entry: EntryArgs,
    start: Timestamp,
    stop: Timestamp,
}

fn invalid(message: impl Into<String>) -> Box<dyn std::error::Error + Send> {
    Box::new(io::Error::new(io::ErrorKind::InvalidInput, message.into()))
}

fn whole_seconds(value: &str) -> Option<SignedDuration> {
    value
        .parse::<SignedDuration>()
        .ok()
        .filter(|d| d.subsec_nanos() == 0)
}

fn parse_start(value: &str, now: Timestamp) -> ResultWithDefaultError<Timestamp> {
    if let Ok(timestamp) = value.parse::<Timestamp>() {
        return Ok(timestamp);
    }
    let offset = whole_seconds(value)
        .filter(|d| d.is_negative())
        .ok_or_else(|| {
            invalid("--start must be a negative offset (e.g. -2h) or an RFC3339 timestamp")
        })?;
    now.checked_add(offset)
        .map_err(|_| invalid("--start is out of range"))
}

impl LogCommand {
    /// Resolve both boundaries against one clock reading before running templates or making requests.
    pub fn new(
        entry: EntryArgs,
        duration: &str,
        start: Option<&str>,
        now: Timestamp,
    ) -> ResultWithDefaultError<Self> {
        let duration = whole_seconds(duration)
            .filter(|d| d.is_positive())
            .ok_or_else(|| {
                invalid("--duration must be positive and in whole seconds, e.g. 30m or 1h15m")
            })?;
        let start = match start {
            None => now
                .checked_sub(duration)
                .map_err(|_| invalid("--duration is too large"))?,
            Some(value) => parse_start(value, now)?,
        };
        let stop = start
            .checked_add(duration)
            .map_err(|_| invalid("--start plus --duration is out of range"))?;
        if stop > now {
            return Err(invalid("--start plus --duration cannot be in the future"));
        }
        Ok(Self { entry, start, stop })
    }

    pub async fn execute(self, api_client: impl ApiClient) -> ResultWithDefaultError<()> {
        self.execute_with_config(api_client, directory_defaults)
            .await
    }

    pub(crate) async fn execute_with_config(
        self,
        api_client: impl ApiClient,
        load_config: impl FnOnce(Entities) -> ResultWithDefaultError<TimeEntry>,
    ) -> ResultWithDefaultError<()> {
        let (mut entry, context) = prepare_entry(&api_client, self.entry, load_config).await?;
        if let Some(project) = &entry.project {
            if context
                .projects
                .values()
                .any(|p| p.name == project.name && p.id != project.id)
            {
                return Err(invalid(format!(
                    "Ambiguous project name '{}': multiple projects match",
                    project.name
                )));
            }
            if entry.workspace_id != -1 && entry.workspace_id != project.workspace_id {
                return Err(invalid(format!(
                    "Project '{}' is not in the configured workspace",
                    project.name
                )));
            }
            entry.workspace_id = project.workspace_id;
        } else if entry.workspace_id == -1 {
            entry.workspace_id = context.default_workspace_id;
        }
        entry.start = self.start;
        let entry = entry.as_stopped_time_entry(self.stop);
        let id = api_client.create_time_entry(entry.clone()).await?;
        println!("{} {id}\n{entry}", "Time entry logged".green());
        Ok(())
    }
}

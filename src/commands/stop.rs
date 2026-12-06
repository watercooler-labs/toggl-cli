use crate::api;
use crate::models;
use api::client::ApiClient;
use colored::Colorize;
use jiff::Timestamp;
use models::{ResultWithDefaultError, TimeEntry};

pub struct StopCommand;

pub enum StopCommandOrigin {
    CommandLine,
}

impl StopCommand {
    pub async fn execute(
        api_client: &impl ApiClient,
        origin: StopCommandOrigin,
    ) -> ResultWithDefaultError<Option<TimeEntry>> {
        let entities = api_client.get_entities().await?;
        match entities.running_time_entry() {
            None => {
                match origin {
                    StopCommandOrigin::CommandLine => {
                        println!("{}", "No time entry is running at the moment".yellow())
                    }
                };

                Ok(None)
            }
            Some(running_time_entry) => {
                let stop_time = Timestamp::now();
                let stopped_time_entry = running_time_entry.as_stopped_time_entry(stop_time);
                api_client
                    .update_time_entry(stopped_time_entry.clone())
                    .await?;

                let message = match origin {
                    StopCommandOrigin::CommandLine => "Time entry stopped successfully".green(),
                };

                println!("{}\n{}", message, stopped_time_entry.clone());

                Ok(Some(stopped_time_entry))
            }
        }
    }
}

/// Recheck after selection, then stop without rewriting project/task identifiers or other fields.
pub async fn stop_current_timer(
    api_client: &impl ApiClient,
    context: &crate::api::models::TimerContext,
) -> ResultWithDefaultError<Option<TimeEntry>> {
    let Some(running) = api_client.get_current_time_entry().await? else {
        return Ok(None);
    };
    let stopped = api_client
        .stop_time_entry(running.workspace_id, running.id)
        .await?;
    let stopped = context.hydrate_time_entry(&stopped);
    println!("{}\n{}", "Running time entry stopped".yellow(), stopped);
    Ok(Some(stopped))
}

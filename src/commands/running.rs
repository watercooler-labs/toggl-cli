use crate::api;
use crate::models;
use api::client::ApiClient;
use colored::Colorize;
use models::ResultWithDefaultError;

pub struct RunningTimeEntryCommand;

impl RunningTimeEntryCommand {
    pub async fn execute(api_client: impl ApiClient) -> ResultWithDefaultError<()> {
        match api_client.get_current_time_entry().await? {
            None => println!("{}", "No time entry is running at the moment".yellow()),
            Some(running) => {
                let context = api_client.get_time_entry_context(&running).await?;
                println!("{}", context.hydrate_time_entry(&running));
            }
        }

        Ok(())
    }
}

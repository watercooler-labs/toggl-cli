use crate::api::client::ApiClient;
use crate::models::ResultWithDefaultError;
use colored::Colorize;

use super::entry_metadata::EntryMetadata;

pub struct DeleteCommand;

impl DeleteCommand {
    pub async fn execute(api_client: impl ApiClient, id: i64) -> ResultWithDefaultError<()> {
        match api_client.get_time_entry(id).await? {
            None => println!("{}", format!("No time entry found with id {id}").yellow()),
            Some(fetched) => {
                let entry = fetched.entry;
                let metadata = EntryMetadata::for_entry(&api_client, &entry).await?;
                api_client.delete_time_entry(entry.workspace_id, id).await?;
                println!(
                    "{}\n{}",
                    "Time entry deleted successfully".green(),
                    metadata.context.hydrate_time_entry(&entry)
                );
            }
        }

        Ok(())
    }
}

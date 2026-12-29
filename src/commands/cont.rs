use crate::api::client::ApiClient;
use crate::api::models::{NetworkTimeEntry, TimerContext};
use crate::commands::stop::stop_current_timer;
use crate::models::ResultWithDefaultError;
use crate::picker::{ItemPicker, PickableItem};
use crate::time_entry_rows::TimeEntryRows;
use colored::Colorize;
use jiff::Timestamp;

pub struct ContinueCommand;

impl ContinueCommand {
    pub async fn execute_by_id(api_client: impl ApiClient, id: i64) -> ResultWithDefaultError<()> {
        let Some(fetched) = api_client.get_time_entry(id).await? else {
            println!("{}", format!("No time entry found with id {id}").yellow());
            return Ok(());
        };
        let entry = fetched.entry;
        if entry.duration < 0 {
            println!("{}", format!("Time entry {id} is already running").yellow());
            return Ok(());
        }

        let context = api_client.get_time_entry_context(&entry).await?;
        continue_entry(&api_client, &context, entry).await
    }

    pub async fn execute(
        api_client: impl ApiClient,
        picker: Option<Box<dyn ItemPicker>>,
        verbose: bool,
    ) -> ResultWithDefaultError<()> {
        let context = api_client.get_timer_context().await?;
        let history = api_client.get_time_entry_history().await?;
        if history.is_empty() {
            println!("{}", "No time entries in last 90 days".red());
            return Ok(());
        }

        let time_entry_to_continue = match picker {
            None => get_first_stopped_time_entry(history),
            Some(picker) => {
                let rows = TimeEntryRows::new(verbose, history.iter().any(|entry| entry.billable));
                let items = history
                    .iter()
                    .map(|entry| {
                        PickableItem::from_time_entry(&context.hydrate_time_entry(entry), &rows)
                    })
                    .collect();
                let picked_key = picker.pick(items)?;
                Some(
                    history
                        .iter()
                        .find(|entry| entry.id == picked_key.id)
                        .cloned()
                        .ok_or_else(|| {
                            Box::new(std::io::Error::other(
                                "Selected time entry no longer exists",
                            )) as Box<dyn std::error::Error + Send>
                        })?,
                )
            }
        };

        let Some(entry) = time_entry_to_continue else {
            println!("{}", "No time entry to continue".red());
            return Ok(());
        };
        continue_entry(&api_client, &context, entry).await
    }
}

async fn continue_entry(
    api_client: &impl ApiClient,
    context: &TimerContext,
    entry: NetworkTimeEntry,
) -> ResultWithDefaultError<()> {
    // Resolve a candidate (and allow cancellation) before stopping anything.
    stop_current_timer(api_client, context).await?;
    let start = Timestamp::now();
    let mut continued_entry = NetworkTimeEntry {
        id: -1,
        start,
        stop: None,
        duration: -start.as_second(),
        created_with: Some(crate::constants::CLIENT_NAME.to_string()),
        ..entry
    };
    continued_entry.id = api_client
        .create_network_time_entry(continued_entry.clone())
        .await?;
    println!(
        "{}\n{}",
        "Time entry continued successfully".green(),
        context.hydrate_time_entry(&continued_entry)
    );
    Ok(())
}

fn get_first_stopped_time_entry(time_entries: Vec<NetworkTimeEntry>) -> Option<NetworkTimeEntry> {
    time_entries.into_iter().find(|entry| entry.duration >= 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::client::MockApiClient,
        models::TimeEntry,
        test_support::{self, CancelPicker},
    };

    #[test]
    fn finds_a_stopped_entry_regardless_of_running_entry_position() {
        let running: NetworkTimeEntry = TimeEntry {
            id: 1,
            ..TimeEntry::default()
        }
        .into();
        let stopped: NetworkTimeEntry = TimeEntry {
            id: 2,
            ..TimeEntry::default().as_stopped_time_entry(Timestamp::now())
        }
        .into();
        for entries in [
            vec![running.clone(), stopped.clone()],
            vec![stopped.clone(), running.clone()],
        ] {
            assert_eq!(get_first_stopped_time_entry(entries).unwrap().id, 2);
        }
        assert!(get_first_stopped_time_entry(vec![running]).is_none());
        assert!(get_first_stopped_time_entry(Vec::new()).is_none());
    }

    #[tokio::test]
    async fn cancellation_or_no_candidate_does_not_stop_a_timer() {
        for interactive in [false, true] {
            let mut client = MockApiClient::new();
            client
                .expect_get_timer_context()
                .times(1)
                .returning(|| Ok(test_support::timer_context()));
            client
                .expect_get_time_entry_history()
                .times(1)
                .returning(|| Ok(vec![TimeEntry::default().into()]));
            let picker = interactive.then(|| Box::new(CancelPicker) as Box<dyn ItemPicker>);
            let result = ContinueCommand::execute(client, picker, false).await;
            assert_eq!(result.is_err(), interactive);
        }
    }

    #[tokio::test]
    async fn continues_after_stopping_without_a_fragile_refetch() {
        let mut client = MockApiClient::new();
        client
            .expect_get_timer_context()
            .times(1)
            .returning(|| Ok(test_support::timer_context()));
        client
            .expect_get_time_entry_history()
            .times(1)
            .returning(|| {
                Ok(vec![
                    TimeEntry {
                        id: 1,
                        ..TimeEntry::default()
                    }
                    .into(),
                    TimeEntry {
                        id: 2,
                        description: "resume me".into(),
                        duration: 60,
                        stop: Some(Timestamp::now()),
                        ..TimeEntry::default()
                    }
                    .into(),
                ])
            });
        client
            .expect_get_current_time_entry()
            .times(1)
            .returning(|| {
                Ok(Some(
                    TimeEntry {
                        id: 3,
                        workspace_id: 1,
                        ..TimeEntry::default()
                    }
                    .into(),
                ))
            });
        let mut sequence = mockall::Sequence::new();
        client
            .expect_stop_time_entry()
            .times(1)
            .in_sequence(&mut sequence)
            .withf(|workspace_id, id| *workspace_id == 1 && *id == 3)
            .returning(|_, _| {
                Ok(TimeEntry::default()
                    .as_stopped_time_entry(Timestamp::now())
                    .into())
            });
        client
            .expect_create_network_time_entry()
            .times(1)
            .in_sequence(&mut sequence)
            .withf(|entry| entry.description == "resume me" && entry.duration < 0)
            .returning(|_| Ok(3));
        ContinueCommand::execute(client, None, false).await.unwrap();
    }
}

use super::new_entry::{directory_defaults, prepare_entry};
use crate::api;
use crate::arguments::EntryArgs;
use crate::commands;
use crate::models;
use crate::models::Entities;
use crate::picker::ItemPicker;
use crate::picker::PickableItem;
use crate::picker::PickableItemKind;
use crate::utilities;
use api::client::ApiClient;
use colored::Colorize;
use commands::stop::stop_current_timer;
use models::{ResultWithDefaultError, TimeEntry};

pub struct StartCommand;

#[cfg(test)]
mod tests;

fn interactively_create_time_entry(
    time_entry: TimeEntry,
    entities: Entities,
    picker: Box<dyn ItemPicker>,
) -> ResultWithDefaultError<TimeEntry> {
    let yes_or_default_no = [
        "y".to_string(),
        "n".to_string(),
        "N".to_string(),
        "".to_string(),
    ];

    let (project, task) = match time_entry.project {
        Some(_) => (time_entry.project, None),
        None => {
            if entities.projects.is_empty() {
                (None, None)
            } else {
                let mut pickable_items: Vec<PickableItem> = entities
                    .projects
                    .clone()
                    .into_values()
                    .map(PickableItem::from_project)
                    .collect();

                pickable_items.extend(
                    entities
                        .tasks
                        .clone()
                        .into_values()
                        .map(PickableItem::from_task),
                );

                let picked_key = picker.pick(pickable_items)?;
                match picked_key.kind {
                    PickableItemKind::TimeEntry => (None, None),
                    PickableItemKind::Project => {
                        (entities.projects.get(&picked_key.id).cloned(), None)
                    }
                    PickableItemKind::Task => {
                        let task =
                            entities.tasks.get(&picked_key.id).cloned().ok_or_else(|| {
                                Box::new(std::io::Error::other("Selected task no longer exists"))
                                    as Box<dyn std::error::Error + Send>
                            })?;
                        (Some(task.project.clone()), Some(task))
                    }
                }
            }
        }
    };

    // Only ask for billable if the user didn't provide a value AND if the selected project doesn't have a default billable setting.
    let billable = time_entry.billable
        || project.clone().and_then(|p| p.billable).unwrap_or_else(|| {
            utilities::read_from_stdin_with_constraints(
                "Is your time entry billable? (y/N): ",
                &yes_or_default_no,
            ) == "y"
        });

    let task = task.or(time_entry.task.clone());

    Ok(TimeEntry {
        billable,
        project,
        task,
        ..time_entry
    })
}

impl StartCommand {
    pub async fn execute(
        api_client: impl ApiClient,
        picker: Box<dyn ItemPicker>,
        args: EntryArgs,
        interactive: bool,
    ) -> ResultWithDefaultError<()> {
        Self::execute_with_config(api_client, picker, args, interactive, directory_defaults).await
    }

    pub(crate) async fn execute_with_config(
        api_client: impl ApiClient,
        picker: Box<dyn ItemPicker>,
        args: EntryArgs,
        interactive: bool,
        load_config: impl FnOnce(Entities) -> ResultWithDefaultError<TimeEntry>,
    ) -> ResultWithDefaultError<()> {
        let (mut entry, context) = prepare_entry(&api_client, args, load_config).await?;
        if entry.workspace_id == -1 {
            entry.workspace_id = context.default_workspace_id;
        }
        if interactive {
            entry =
                interactively_create_time_entry(entry, context.clone().into_entities(), picker)?;
        }

        // Validate configuration, flags and interactive selection before making
        // any writes. A typo or cancelled picker must leave the old timer alone.
        stop_current_timer(&api_client, &context).await?;
        let time_entry_to_create = entry.as_running_time_entry(jiff::Timestamp::now());
        api_client
            .create_time_entry(time_entry_to_create.clone())
            .await?;
        println!("{}\n{}", "Time entry started".green(), time_entry_to_create);

        Ok(())
    }
}

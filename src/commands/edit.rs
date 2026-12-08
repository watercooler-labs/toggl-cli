use super::entry_metadata::EntryMetadata;
use crate::api::client::ApiClient;
use crate::api::models::{NetworkTimeEntry, NetworkUpdateTimeEntry};
use crate::models::{ResultWithDefaultError, TimeEntry};
use crate::parcel::Parcel;
use colored::Colorize;
use jiff::Timestamp;

pub struct EditCommand;

impl EditCommand {
    #[allow(clippy::too_many_arguments)]
    pub async fn execute(
        api_client: impl ApiClient,
        id: Option<i64>,
        description: Option<String>,
        project_name: Option<String>,
        tags: Option<Vec<String>>,
        start_time: Option<String>,
        stop_time: Option<String>,
    ) -> ResultWithDefaultError<()> {
        Self::execute_with_editor(
            api_client,
            id,
            description,
            project_name,
            tags,
            start_time,
            stop_time,
            |entry| entry.update_in_editor(),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn execute_with_editor(
        api_client: impl ApiClient,
        id: Option<i64>,
        description: Option<String>,
        project_name: Option<String>,
        tags: Option<Vec<String>>,
        start_time: Option<String>,
        stop_time: Option<String>,
        editor: impl FnOnce(&TimeEntry) -> ResultWithDefaultError<TimeEntry>,
    ) -> ResultWithDefaultError<()> {
        let id = match id {
            Some(id) => id,
            None => {
                let entries = api_client.get_time_entry_history().await?;
                let selected = entries
                    .iter()
                    .find(|entry| entry.duration < 0)
                    .or_else(|| entries.iter().max_by_key(|entry| entry.start));
                let Some(entry) = selected else {
                    println!("{}", "No matching time entry found".yellow());
                    return Ok(());
                };
                entry.id
            }
        };
        // All edits retain raw associations and fetched ownership. Display metadata may
        // be stale or missing; it must never silently clear a project/task on a write.
        edit_by_id(
            &api_client,
            id,
            description,
            project_name,
            tags,
            start_time,
            stop_time,
            editor,
        )
        .await
    }
}

fn parse_timestamp(field: &str, value: &str) -> ResultWithDefaultError<Timestamp> {
    value
        .parse::<Timestamp>()
        .map_err(|e| -> Box<dyn std::error::Error + Send> {
            Box::new(std::io::Error::other(format!(
                "{field} \"{value}\" is not a valid RFC3339 timestamp: {e}"
            )))
        })
}

#[allow(clippy::too_many_arguments)]
async fn edit_by_id(
    api: &impl ApiClient,
    id: i64,
    description: Option<String>,
    project_name: Option<String>,
    tags: Option<Vec<String>>,
    start_time: Option<String>,
    stop_time: Option<String>,
    editor: impl FnOnce(&TimeEntry) -> ResultWithDefaultError<TimeEntry>,
) -> ResultWithDefaultError<()> {
    let Some(fetched) = api.get_time_entry(id).await? else {
        println!("{}", "No matching time entry found".yellow());
        return Ok(());
    };
    let user_id = fetched.owner_for_update()?;
    let mut entry = fetched.entry;
    let mut metadata = EntryMetadata::default();
    let has_flag_edits = description.is_some()
        || project_name.is_some()
        || tags.is_some()
        || start_time.is_some()
        || stop_time.is_some();
    let original_start = entry.start;
    let original_stop = entry.stop;

    if has_flag_edits {
        if let Some(description) = description {
            entry.description = description;
        }
        if let Some(name) = project_name {
            let project_id = if name.is_empty() {
                None
            } else {
                metadata.load_projects(api).await?;
                Some(resolve_project_id(api, &mut metadata, entry.workspace_id, &name).await?)
            };
            if project_id != entry.project_id || project_id.is_none() {
                entry.task_id = None;
            }
            entry.project_id = project_id;
        }
        if let Some(tags) = tags {
            entry.tags = Some(if tags.len() == 1 && tags[0].is_empty() {
                Vec::new()
            } else {
                tags
            });
        }
        if let Some(value) = start_time {
            entry.start = parse_timestamp("start-time", &value)?;
        }
        if let Some(value) = stop_time {
            entry.stop = if value.is_empty() {
                None
            } else {
                Some(parse_timestamp("stop-time", &value)?)
            };
        }
    } else {
        metadata = EntryMetadata::for_entry(api, &entry).await?;
        let base = metadata.context.hydrate_time_entry(&entry);
        let edited = editor(&base)?;
        let project_name = edited.project.as_ref().map(|p| p.name.as_str());
        let task_name = edited.task.as_ref().map(|t| t.name.as_str());
        let project_changed = project_name != base.project.as_ref().map(|p| p.name.as_str());
        let task_changed = task_name != base.task.as_ref().map(|t| t.name.as_str());
        // An unchanged blank display field may hide an unresolved raw association.
        // Preserve it, rather than round-tripping display None into a destructive clear.
        if project_changed {
            entry.project_id = if let Some(name) = project_name {
                metadata.load_projects(api).await?;
                Some(resolve_project_id(api, &mut metadata, entry.workspace_id, name).await?)
            } else {
                None
            };
            if entry.task_id.is_some() && base.task.is_none() && task_name.is_none() {
                return Err(edit_error(
                    "Cannot change project while the existing task is unresolved; use --project to explicitly replace or remove the association".into(),
                ));
            }
            entry.task_id = None;
        }
        if task_changed || project_changed {
            entry.task_id = if let Some(name) = task_name {
                let project_id = entry
                    .project_id
                    .ok_or_else(|| edit_error(format!("Task \"{name}\" requires a project")))?;
                metadata.load_tasks(api).await?;
                Some(
                    resolve_task_id(api, &mut metadata, entry.workspace_id, project_id, name)
                        .await?,
                )
            } else {
                None
            };
        }
        entry.description = edited.description;
        entry.start = edited.start;
        entry.stop = edited.stop;
        entry.billable = edited.billable;
        if edited.tags != base.tags {
            entry.tags = Some(edited.tags);
        }
    }
    if entry.start != original_start || entry.stop != original_stop {
        update_duration(&mut entry);
    }
    if entry.project_id.is_some() || entry.task_id.is_some() {
        metadata.load_projects(api).await?;
    }
    if entry.task_id.is_some() {
        metadata.load_tasks(api).await?;
    }
    api.update_network_time_entry(NetworkUpdateTimeEntry {
        entry: entry.clone(),
        user_id,
    })
    .await?;
    println!(
        "{}\n{}",
        "Time entry updated successfully".green(),
        metadata.context.hydrate_time_entry(&entry)
    );
    Ok(())
}

fn update_duration(entry: &mut NetworkTimeEntry) {
    entry.duration = match entry.stop {
        Some(stop) => (stop - entry.start).as_secs(),
        None => -entry.start.as_second(),
    };
}

fn edit_error(message: String) -> Box<dyn std::error::Error + Send> {
    Box::new(std::io::Error::other(message))
}

async fn resolve_project_id(
    api: &impl ApiClient,
    metadata: &mut EntryMetadata,
    workspace_id: i64,
    name: &str,
) -> ResultWithDefaultError<i64> {
    if !metadata
        .context
        .projects
        .values()
        .any(|p| p.workspace_id == workspace_id && p.name == name)
    {
        metadata.refresh(api).await?;
    }
    let mut matches = metadata
        .context
        .projects
        .values()
        .filter(|p| p.workspace_id == workspace_id && p.name == name);
    let project = matches
        .next()
        .ok_or_else(|| edit_error(format!("Project \"{name}\" not found")))?;
    if matches.next().is_some() {
        return Err(edit_error(format!(
            "Project \"{name}\" is ambiguous in this workspace"
        )));
    }
    Ok(project.id)
}

async fn resolve_task_id(
    api: &impl ApiClient,
    metadata: &mut EntryMetadata,
    workspace_id: i64,
    project_id: i64,
    name: &str,
) -> ResultWithDefaultError<i64> {
    if !metadata
        .context
        .tasks
        .values()
        .any(|t| t.workspace_id == workspace_id && t.project.id == project_id && t.name == name)
    {
        metadata.refresh(api).await?;
    }
    let mut matches =
        metadata.context.tasks.values().filter(|t| {
            t.workspace_id == workspace_id && t.project.id == project_id && t.name == name
        });
    let task = matches
        .next()
        .ok_or_else(|| edit_error(format!("Task \"{name}\" not found in the resolved project")))?;
    if matches.next().is_some() {
        return Err(edit_error(format!(
            "Task \"{name}\" is ambiguous in the resolved project"
        )));
    }
    Ok(task.id)
}

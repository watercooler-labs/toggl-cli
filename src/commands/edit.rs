use super::entry_metadata::EntryMetadata;
use crate::api::client::ApiClient;
use crate::api::models::{NetworkTimeEntry, NetworkUpdateTimeEntry};
use crate::constants::DEFAULT_ENTITY_ID;
use crate::models::{Entities, ResultWithDefaultError, TimeEntry};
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
        if let Some(id) = id {
            return edit_by_id(
                &api_client,
                id,
                description,
                project_name,
                tags,
                start_time,
                stop_time,
                editor,
            )
            .await;
        }
        let entities = api_client.get_entities().await?;
        let entry = match select_entry(&entities, id) {
            Some(entry) => entry,
            None => {
                println!("{}", "No matching time entry found".yellow());
                return Ok(());
            }
        };

        let has_flag_edits = description.is_some()
            || project_name.is_some()
            || tags.is_some()
            || start_time.is_some()
            || stop_time.is_some();

        let updated = if has_flag_edits {
            apply_flag_edits(
                &entities,
                entry,
                description,
                project_name,
                tags,
                start_time,
                stop_time,
            )?
        } else {
            resolve_editor_edits(&entities, editor(&entry)?)?
        };

        api_client.update_time_entry(updated.clone()).await?;
        println!("{}\n{}", "Time entry updated successfully".green(), updated);
        Ok(())
    }
}

fn select_entry(entities: &Entities, id: Option<i64>) -> Option<TimeEntry> {
    if let Some(id) = id {
        return entities.time_entries.iter().find(|te| te.id == id).cloned();
    }
    entities.running_time_entry().or_else(|| {
        entities
            .time_entries
            .iter()
            .max_by_key(|te| te.start)
            .cloned()
    })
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
fn apply_flag_edits(
    entities: &Entities,
    entry: TimeEntry,
    description: Option<String>,
    project_name: Option<String>,
    tags: Option<Vec<String>>,
    start_time: Option<String>,
    stop_time: Option<String>,
) -> ResultWithDefaultError<TimeEntry> {
    let project = match project_name.as_deref() {
        Some("") => None,
        Some(name) => match entities.projects.values().find(|p| p.name == name).cloned() {
            Some(project) => Some(project),
            None => {
                return Err(Box::new(std::io::Error::other(format!(
                    "Project \"{name}\" not found"
                ))));
            }
        },
        None => entry.project.clone(),
    };

    let tags = match tags {
        Some(ref t) if t.len() == 1 && t[0].is_empty() => Vec::new(),
        Some(t) => t,
        None => entry.tags.clone(),
    };

    let start = match start_time.as_deref() {
        Some(value) => parse_timestamp("start-time", value)?,
        None => entry.start,
    };

    let stop = match stop_time.as_deref() {
        Some("") => None,
        Some(value) => Some(parse_timestamp("stop-time", value)?),
        None => entry.stop,
    };

    let duration = match stop {
        Some(stop) => (stop - start).as_secs(),
        None => -start.as_second(),
    };

    Ok(TimeEntry {
        description: description.unwrap_or(entry.description.clone()),
        project,
        tags,
        start,
        stop,
        duration,
        ..entry
    })
}

fn resolve_editor_edits(
    entities: &Entities,
    edited: TimeEntry,
) -> ResultWithDefaultError<TimeEntry> {
    let project = match edited.project {
        Some(p) if p.id != DEFAULT_ENTITY_ID => Some(p),
        Some(p) => Some(
            entities
                .project_for_name(edited.workspace_id, &p.name)
                .ok_or_else(|| -> Box<dyn std::error::Error + Send> {
                    Box::new(std::io::Error::other(format!(
                        "Project \"{}\" not found",
                        p.name
                    )))
                })?,
        ),
        None => None,
    };

    let task = match edited.task {
        Some(t) if t.id != DEFAULT_ENTITY_ID => Some(t),
        Some(t) => {
            let project_id = project.as_ref().map(|p| p.id).ok_or_else(
                || -> Box<dyn std::error::Error + Send> {
                    Box::new(std::io::Error::other(format!(
                        "Task \"{}\" requires a project",
                        t.name
                    )))
                },
            )?;
            Some(
                entities
                    .task_for_name(edited.workspace_id, project_id, &t.name)
                    .ok_or_else(|| -> Box<dyn std::error::Error + Send> {
                        Box::new(std::io::Error::other(format!(
                            "Task \"{}\" not found in the resolved project",
                            t.name
                        )))
                    })?,
            )
        }
        None => None,
    };

    Ok(TimeEntry {
        project,
        task,
        ..edited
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
                Some(resolve_project_id(&metadata, entry.workspace_id, &name)?)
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
                Some(resolve_project_id(&metadata, entry.workspace_id, name)?)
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
                Some(resolve_task_id(
                    &metadata,
                    entry.workspace_id,
                    project_id,
                    name,
                )?)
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

fn resolve_project_id(
    metadata: &EntryMetadata,
    workspace_id: i64,
    name: &str,
) -> ResultWithDefaultError<i64> {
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

fn resolve_task_id(
    metadata: &EntryMetadata,
    workspace_id: i64,
    project_id: i64,
    name: &str,
) -> ResultWithDefaultError<i64> {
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

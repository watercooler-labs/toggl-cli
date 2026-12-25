use crate::api::{client::ApiClient, models::TimerContext};
use crate::arguments::EntryArgs;
use crate::config;
use crate::error::ConfigError;
use crate::models::{Entities, ResultWithDefaultError, TimeEntry};

pub(super) fn directory_defaults(entities: Entities) -> ResultWithDefaultError<TimeEntry> {
    match config::locate::locate_config_path() {
        Ok(path) => config::parser::get_config_from_file(path)?.get_default_entry(entities),
        Err(err) if matches!(err.downcast_ref(), Some(ConfigError::FileNotFound)) => {
            Ok(TimeEntry::default())
        }
        Err(err) => Err(err),
    }
}

/// Resolve directory defaults and flag overrides without prompting or touching a timer.
pub(super) async fn prepare_entry(
    api_client: &impl ApiClient,
    args: EntryArgs,
    load_config: impl FnOnce(Entities) -> ResultWithDefaultError<TimeEntry>,
) -> ResultWithDefaultError<(TimeEntry, TimerContext)> {
    let mut context = api_client.get_timer_context().await?;
    let missing_selection = args.project.as_ref().is_some_and(|name| {
        let project = context.projects.values().find(|p| p.name == *name);
        project.is_none()
            || args.task.as_ref().is_some_and(|task_name| {
                !context
                    .tasks
                    .values()
                    .any(|t| t.name == *task_name && Some(t.project.id) == project.map(|p| p.id))
            })
    });
    if missing_selection {
        if let Some(refreshed) = api_client.refresh_timer_context().await? {
            context = refreshed;
        }
    }
    let defaults = load_config(context.clone().into_entities())?;
    let (project, task) = if let Some(name) = args.project {
        let project = context
            .projects
            .values()
            .find(|p| p.name == name)
            .ok_or_else(|| {
                Box::new(std::io::Error::other(format!(
                    "Project \"{name}\" not found"
                ))) as Box<dyn std::error::Error + Send>
            })?;
        let task = if let Some(task_name) = args.task {
            // Task names are only unique within a project.
            let tasks = context
                .tasks
                .values()
                .filter(|t| t.project.id == project.id);
            match tasks.clone().find(|t| t.name == task_name) {
                Some(task) => Some(task.clone()),
                None => {
                    let mut available = tasks.map(|t| t.name.as_str()).collect::<Vec<_>>();
                    available.sort_unstable();
                    let hint = if available.is_empty() {
                        format!("Project \"{name}\" has no tasks")
                    } else {
                        format!("Tasks in \"{name}\": {}", available.join(", "))
                    };
                    return Err(Box::new(std::io::Error::other(format!(
                        "Task \"{task_name}\" not found\n{hint}"
                    ))));
                }
            }
        } else {
            // A project override can only keep a task belonging to that project.
            defaults.task.filter(|t| t.project.id == project.id)
        };
        (Some(project.clone()), task)
    } else {
        if args.task.is_some() {
            return Err(Box::new(std::io::Error::other("--task requires --project")));
        }
        (defaults.project, defaults.task)
    };

    let entry = TimeEntry {
        description: args.description.unwrap_or(defaults.description),
        tags: args.tags.unwrap_or(defaults.tags),
        billable: args.billable
            || defaults.billable
            || project.as_ref().is_some_and(|p| p.billable == Some(true)),
        project,
        task,
        workspace_id: defaults.workspace_id,
        ..TimeEntry::default()
    };
    Ok((entry, context))
}

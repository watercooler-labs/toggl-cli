use crate::api::client::ApiClient;
use crate::api::models::NetworkProject;
use crate::arguments::{Entity, ListArgs};
use crate::models::{Client, Project, ResultWithDefaultError, Task};
use crate::time_entry_rows::TimeEntryRows;
use serde::Serialize;
use std::collections::HashMap;
use std::io::{self, BufWriter, Write};

pub struct ListCommand;

fn write_items<T: Serialize + std::fmt::Display>(
    writer: &mut impl Write,
    items: &[T],
    json: bool,
) -> ResultWithDefaultError<()> {
    if json {
        write_json(writer, items)?;
    } else {
        for item in items {
            writeln!(writer, "{item}")
                .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
        }
    }
    Ok(())
}

fn write_json(
    writer: &mut impl Write,
    value: &(impl Serialize + ?Sized),
) -> ResultWithDefaultError<()> {
    serde_json::to_writer_pretty(&mut *writer, value)
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    writeln!(writer).map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
    Ok(())
}

impl ListCommand {
    pub async fn execute(api_client: impl ApiClient, args: ListArgs) -> ResultWithDefaultError<()> {
        let mut writer = BufWriter::new(io::stdout());
        Self::execute_to(api_client, args, &mut writer).await?;
        writer
            .flush()
            .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
        Ok(())
    }

    pub(crate) async fn execute_to(
        api_client: impl ApiClient,
        args: ListArgs,
        writer: &mut impl Write,
    ) -> ResultWithDefaultError<()> {
        let ListArgs {
            number,
            json: json_flag,
            verbose,
            since,
            until,
            entity,
        } = args;
        let limit = number.unwrap_or(usize::MAX);
        if let Some(Entity::Tag { json }) = entity {
            let user = api_client.get_user_profile().await?;
            let tags = api_client.get_tags(user.default_workspace_id).await?;
            let tags = tags.iter().take(limit).collect::<Vec<_>>();
            return write_items(writer, &tags, json_flag || json);
        }

        let entity = entity.unwrap_or(Entity::TimeEntry {
            json: false,
            verbose: false,
        });

        // Fetch successfully before printing anything: an outage is not an empty list.
        match entity {
            Entity::TimeEntry {
                json,
                verbose: entry_verbose,
            } => {
                let mut entries = if since.is_some() || until.is_some() {
                    api_client.get_time_entries_filtered(since, until).await?
                } else {
                    api_client.get_entities().await?.time_entries
                };
                entries.truncate(limit);
                if json_flag || json {
                    return write_json(writer, &entries);
                }
                let rows = TimeEntryRows::new(
                    verbose || entry_verbose,
                    entries.iter().any(|e| e.billable),
                );
                for entry in &entries {
                    writeln!(writer, "{}", rows.render(entry))
                        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
                }
                Ok(())
            }
            Entity::Project { json } => {
                let projects = api_client
                    .get_projects()
                    .await?
                    .into_iter()
                    .map(|project| (project.id, project))
                    .collect::<HashMap<_, _>>()
                    .into_values()
                    .take(limit)
                    .collect();
                let projects = hydrate_projects(&api_client, projects, json_flag || json).await?;
                write_items(writer, &projects, json_flag || json)
            }
            Entity::Task { json, project } => {
                let network_tasks = api_client.get_tasks().await?;
                if network_tasks.is_empty() {
                    return if json_flag || json {
                        write_json(writer, &Vec::<Task>::new())
                    } else {
                        Ok(())
                    };
                }
                let projects = api_client
                    .get_projects()
                    .await?
                    .into_iter()
                    .map(|project| (project.id, project))
                    .collect::<HashMap<_, _>>();
                // As with get_entities, orphan tasks have no displayable project.
                // Keep raw tasks intact until selection, rather than treating display as IDs.
                let mut tasks = network_tasks
                    .into_iter()
                    .filter(|task| {
                        projects
                            .get(&task.project_id)
                            .is_some_and(|p| project.as_ref().is_none_or(|name| p.name == *name))
                    })
                    .collect::<Vec<_>>();
                tasks.sort_by(|a, b| {
                    (&a.name, &projects[&a.project_id].name, a.id).cmp(&(
                        &b.name,
                        &projects[&b.project_id].name,
                        b.id,
                    ))
                });
                tasks.truncate(limit);
                let selected_projects = tasks
                    .iter()
                    .map(|task| (task.project_id, projects[&task.project_id].clone()))
                    .collect::<HashMap<_, _>>()
                    .into_values()
                    .collect();
                let projects = hydrate_projects(&api_client, selected_projects, json_flag || json)
                    .await?
                    .into_iter()
                    .map(|project| (project.id, project))
                    .collect::<HashMap<_, _>>();
                let tasks = tasks
                    .into_iter()
                    .map(|task| Task {
                        id: task.id,
                        name: task.name,
                        workspace_id: task.workspace_id,
                        project: projects[&task.project_id].clone(),
                    })
                    .collect::<Vec<_>>();
                if json_flag || json {
                    write_json(writer, &tasks)
                } else {
                    for task in tasks {
                        if project.is_some() {
                            writeln!(writer, "{}", task.name)
                        } else {
                            writeln!(writer, "{} @{}", task.name, task.project.name)
                        }
                        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
                    }
                    Ok(())
                }
            }
            Entity::Tag { .. } | Entity::Profile { .. } => unreachable!(),
        }
    }
}

/// Only JSON includes clients, and only selected projects can need them.
async fn hydrate_projects(
    api_client: &impl ApiClient,
    projects: Vec<NetworkProject>,
    enrich_clients: bool,
) -> ResultWithDefaultError<Vec<Project>> {
    let clients = if enrich_clients && projects.iter().any(|project| project.client_id.is_some()) {
        api_client
            .get_clients()
            .await?
            .into_iter()
            .map(|client| {
                (
                    client.id,
                    Client {
                        id: client.id,
                        name: client.name,
                        workspace_id: client.wid,
                    },
                )
            })
            .collect::<HashMap<_, _>>()
    } else {
        HashMap::new()
    };
    Ok(projects
        .into_iter()
        .map(|project| {
            let client = project.client_id.and_then(|id| clients.get(&id).cloned());
            project.into_project(client)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{api::client::MockApiClient, error::ApiError};

    #[tokio::test]
    async fn failed_fetches_never_emit_empty_json_or_errors_on_stdout() {
        for since in [None, Some(jiff::civil::date(2026, 11, 20))] {
            let mut client = MockApiClient::new();
            if since.is_some() {
                client
                    .expect_get_time_entries_filtered()
                    .returning(|_, _| Err(Box::new(ApiError::Network)));
            } else {
                client
                    .expect_get_entities()
                    .returning(|| Err(Box::new(ApiError::Network)));
            }
            let mut output = Vec::new();
            assert!(
                ListCommand::execute_to(
                    client,
                    ListArgs {
                        json: true,
                        since,
                        ..ListArgs::default()
                    },
                    &mut output
                )
                .await
                .is_err()
            );
            assert!(output.is_empty());
        }
    }
}

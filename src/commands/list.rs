use crate::api::client::ApiClient;
use crate::api::models::NetworkProject;
use crate::arguments::{Entity, ListArgs};
use crate::models::{Client, Project, ResultWithDefaultError, Task, TimeEntry};
use colored::Colorize;
use jiff::{tz::TimeZone, Timestamp, ZonedDateTime};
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

fn relative_start(start: Timestamp, now: &ZonedDateTime) -> String {
    // Compare local calendar days, but measure elapsed hours across clock changes.
    let days = (now.date() - now.time_zone().to_datetime(start).date()).get_days();
    let elapsed = now.timestamp() - start;
    let (count, unit) = match days {
        1 => return "yesterday".into(),
        -1 => return "tomorrow".into(),
        0 if elapsed.as_hours() != 0 => (elapsed.as_hours(), "hour"),
        0 if elapsed.as_mins() != 0 => (elapsed.as_mins(), "minute"),
        0 => return "just now".into(),
        days => (i64::from(days), "day"),
    };
    let plural = if count.abs() == 1 { "" } else { "s" };
    if count < 0 {
        format!("in {} {unit}{plural}", -count)
    } else {
        format!("{count} {unit}{plural} ago")
    }
}

fn time_range(entry: &TimeEntry, zone: &TimeZone) -> String {
    let start = zone.to_datetime(entry.start);
    let stop = entry.stop.map(|time| zone.to_datetime(time));
    let clock = if start.second() == 0 && stop.is_none_or(|end| end.second() == 0) {
        "%R"
    } else {
        "%T"
    };
    let end = match stop {
        None => "running".into(),
        Some(end) if start.date() == end.date() => end.strftime(clock).to_string(),
        Some(end) => format!("{} {}", end.date(), end.strftime(clock)),
    };
    format!("{} {} → {end}", start.date(), start.strftime(clock))
}

fn write_time_entries(
    writer: &mut impl Write,
    entries: &[TimeEntry],
    verbose: bool,
    now: &ZonedDateTime,
) -> io::Result<()> {
    // Reserve the leading '$' column only for lists that use it.
    let show_billable = entries.iter().any(|entry| entry.billable);
    for entry in entries {
        let summary = entry.to_string();
        let summary = if show_billable {
            summary.trim_end()
        } else {
            summary.trim()
        };
        let detail = if verbose {
            format!("·  {}  ID {}", time_range(entry, now.time_zone()), entry.id)
        } else {
            format!("·  {}", relative_start(entry.start, now))
        };
        writeln!(writer, "{summary}  {}", detail.dimmed())?;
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
                write_time_entries(
                    writer,
                    &entries,
                    verbose || entry_verbose,
                    &ZonedDateTime::now(),
                )
                .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)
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

    #[test]
    fn time_entry_rows_lead_with_the_summary_and_keep_details_optional() {
        let now = "2026-12-24T09:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .to_zoned_datetime(TimeZone::fixed(jiff::tz::offset(1)));
        let entries = [TimeEntry {
            id: 4_200_000_001,
            description: "Review".into(),
            start: "2026-12-23T22:00:00Z".parse().unwrap(),
            stop: Some("2026-12-23T23:30:00Z".parse().unwrap()),
            duration: 5400,
            ..TimeEntry::default()
        }];
        for (verbose, detail) in [
            (false, "·  yesterday"),
            (
                true,
                "·  2026-12-23 23:00 → 2026-12-24 00:30  ID 4200000001",
            ),
        ] {
            let mut output = Vec::new();
            write_time_entries(&mut output, &entries, verbose, &now).unwrap();
            assert_eq!(
                String::from_utf8(output).unwrap(),
                format!("[1:30:00]  –  Review  {}\n", detail.dimmed())
            );
        }
    }

    #[test]
    fn relative_start_uses_local_calendar_days_and_handles_future_entries() {
        let now = "2026-01-02T00:30:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .to_zoned_datetime(TimeZone::fixed(jiff::tz::offset(2)));
        for (start, expected) in [
            ("2026-01-02T00:29:30Z", "just now"),
            ("2026-01-02T00:29:00Z", "1 minute ago"),
            ("2026-01-02T00:15:00Z", "15 minutes ago"),
            ("2026-01-01T22:00:00Z", "2 hours ago"),
            ("2026-01-01T21:59:00Z", "yesterday"),
            ("2025-12-30T12:00:00Z", "3 days ago"),
            ("2026-01-02T01:30:00Z", "in 1 hour"),
            ("2026-01-02T22:00:00Z", "tomorrow"),
        ] {
            assert_eq!(
                relative_start(start.parse().unwrap(), &now),
                expected,
                "{start}"
            );
        }
    }

    #[test]
    fn time_ranges_use_local_dates_and_mark_running_entries() {
        let zone = TimeZone::posix("IST-5:30").unwrap();
        let mut entry = TimeEntry {
            start: "2026-12-09T18:00:15Z".parse().unwrap(),
            ..TimeEntry::default()
        };
        assert_eq!(time_range(&entry, &zone), "2026-12-09 23:30:15 → running");
        entry.stop = Some("2026-12-09T18:15:30Z".parse().unwrap());
        assert_eq!(time_range(&entry, &zone), "2026-12-09 23:30:15 → 23:45:30");
        entry.stop = Some("2026-12-09T19:00:00Z".parse().unwrap());
        assert_eq!(
            time_range(&entry, &zone),
            "2026-12-09 23:30:15 → 2026-12-10 00:30:00"
        );
    }

    #[test]
    fn relative_start_counts_elapsed_hours_across_the_repeated_hour() {
        let zone = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let now = "2026-11-01T06:45:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .to_zoned_datetime(zone);
        assert_eq!(
            relative_start("2026-11-01T05:45:00Z".parse().unwrap(), &now),
            "1 hour ago"
        );
    }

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
            assert!(ListCommand::execute_to(
                client,
                ListArgs {
                    json: true,
                    since,
                    ..ListArgs::default()
                },
                &mut output
            )
            .await
            .is_err());
            assert!(output.is_empty());
        }
    }
}

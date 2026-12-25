mod fzf;
#[cfg(unix)]
mod skim;

use std::fmt::Display;

use crate::models::{Project, ResultWithDefaultError, Task, TimeEntry};
use crate::time_entry_rows::TimeEntryRows;

#[derive(Clone)]
pub struct PickableItemKey {
    pub id: i64,
    pub kind: PickableItemKind,
}

#[derive(Clone, Copy)]
pub enum PickableItemKind {
    TimeEntry,
    Project,
    Task,
}

pub struct PickableItem {
    key: PickableItemKey,
    formatted: String,
}

impl Display for PickableItemKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}",
            match self.kind {
                PickableItemKind::TimeEntry => "TimeEntry",
                PickableItemKind::Project => "Project",
                PickableItemKind::Task => "Task",
            },
            self.id
        )
    }
}

impl PickableItem {
    pub fn from_time_entry(time_entry: &TimeEntry, rows: &TimeEntryRows) -> PickableItem {
        PickableItem {
            key: PickableItemKey {
                id: time_entry.id,
                kind: PickableItemKind::TimeEntry,
            },
            formatted: rows.render(time_entry),
        }
    }

    pub fn from_project(project: Project) -> PickableItem {
        let formatted_project = format!(
            "{}{}",
            project.name,
            match project.client.clone() {
                Some(c) => format!(" - Client: {}", c.name),
                None => "".to_string(),
            }
        );

        PickableItem {
            key: PickableItemKey {
                id: project.id,
                kind: PickableItemKind::Project,
            },
            formatted: formatted_project,
        }
    }

    pub fn from_task(task: Task) -> PickableItem {
        let formatted_task = format!(
            "{} (Task: {}){}",
            task.project.name,
            task.name,
            match task.project.client.clone() {
                Some(c) => format!(" - Client: {}", c.name),
                None => "".to_string(),
            }
        );

        PickableItem {
            key: PickableItemKey {
                id: task.id,
                kind: PickableItemKind::Task,
            },
            formatted: formatted_task,
        }
    }
}

pub trait ItemPicker {
    fn pick(&self, items: Vec<PickableItem>) -> ResultWithDefaultError<PickableItemKey>;
}

#[cfg(unix)]
pub fn get_picker(force_fzf: bool) -> Box<dyn ItemPicker> {
    if force_fzf {
        Box::new(fzf::FzfPicker)
    } else {
        Box::new(skim::SkimPicker)
    }
}

#[cfg(not(unix))]
pub fn get_picker(_force_fzf: bool) -> Box<dyn ItemPicker> {
    Box::new(fzf::FzfPicker)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::client::MockApiClient, commands::cont::ContinueCommand, error::PickerError,
        test_support,
    };

    struct InspectHistory {
        verbose: bool,
    }

    impl ItemPicker for InspectHistory {
        fn pick(&self, items: Vec<PickableItem>) -> ResultWithDefaultError<PickableItemKey> {
            assert_eq!(items.len(), 1);
            let row = &items[0].formatted;
            assert!(row.starts_with("[0:30:00]  –  Review @"), "{row}");
            assert!(row.contains("alpha"), "{row}");
            assert_eq!(row.contains("ID 4200000001"), self.verbose, "{row}");
            assert_eq!(row.contains('→'), self.verbose, "{row}");
            Err(Box::new(PickerError::Cancelled))
        }
    }

    #[tokio::test]
    async fn continue_uses_the_requested_history_format_before_stopping_anything() {
        for verbose in [false, true] {
            let mut client = MockApiClient::new();
            client
                .expect_get_timer_context()
                .once()
                .returning(|| Ok(test_support::timer_context()));
            client.expect_get_time_entry_history().once().returning(|| {
                let entry = TimeEntry {
                    id: 4_200_000_001,
                    description: "Review".into(),
                    project: Some(test_support::entities().projects[&1].clone()),
                    start: "2026-01-01T12:00:00Z".parse().unwrap(),
                    stop: Some("2026-01-01T12:30:00Z".parse().unwrap()),
                    duration: 1800,
                    ..TimeEntry::default()
                };
                Ok(vec![entry.into()])
            });
            let picker = Box::new(InspectHistory { verbose });
            let err = ContinueCommand::execute(client, Some(picker), verbose)
                .await
                .unwrap_err();
            assert!(matches!(err.downcast_ref(), Some(PickerError::Cancelled)));
        }
    }
}

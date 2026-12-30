use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::models::TimeEntry;

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkTimeEntry {
    pub id: i64,
    #[serde(default, deserialize_with = "deserialize_description")]
    pub description: String,
    pub start: Timestamp,
    pub stop: Option<Timestamp>,
    pub duration: i64,
    pub billable: bool,
    pub workspace_id: i64,
    pub tags: Option<Vec<String>>,
    pub project_id: Option<i64>,
    pub task_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_with: Option<String>,
}

/// Direct reads can include another user's entry. Keep ownership out of creation payloads.
#[derive(Deserialize, Clone, Debug)]
pub struct NetworkTimeEntryWithOwner {
    #[serde(flatten)]
    pub entry: NetworkTimeEntry,
    user_id: Option<i64>,
    uid: Option<i64>,
}

impl NetworkTimeEntryWithOwner {
    pub fn owner_for_update(&self) -> crate::models::ResultWithDefaultError<i64> {
        let reason = match (self.user_id, self.uid) {
            (Some(canonical), Some(legacy)) if canonical != legacy => {
                "response has conflicting user_id and uid"
            }
            (Some(owner), _) | (None, Some(owner)) if owner > 0 => return Ok(owner),
            (None, None) => "response has no user_id or uid",
            _ => "response has an invalid owner ID",
        };
        Err(Box::new(std::io::Error::other(format!(
            "Cannot safely edit time entry {}: {reason}; verify ownership and edit in Toggl, or retry when the API returns consistent ownership metadata",
            self.entry.id
        ))))
    }
}

/// Only direct updates send fetched ownership; creates retain their existing defaults.
#[derive(Serialize)]
pub struct NetworkUpdateTimeEntry {
    #[serde(flatten)]
    pub entry: NetworkTimeEntry,
    pub user_id: i64,
}

// Toggl represents an omitted time-entry description as either null or an empty string.
fn deserialize_description<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkProject {
    pub id: i64,
    pub name: String,
    pub workspace_id: i64,
    pub client_id: Option<i64>,
    pub is_private: bool,
    pub active: bool,
    pub at: Timestamp,
    pub created_at: Timestamp,
    pub server_deleted_at: Option<Timestamp>,
    pub color: String,
    pub billable: Option<bool>,
}

impl NetworkProject {
    /// Convert for display; callers must keep raw identifiers separately for mutations.
    pub fn into_project(self, client: Option<crate::models::Client>) -> crate::models::Project {
        crate::models::Project {
            id: self.id,
            name: self.name,
            workspace_id: self.workspace_id,
            client,
            is_private: self.is_private,
            active: self.active,
            at: self.at,
            created_at: self.created_at,
            color: self.color,
            billable: self.billable,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkClient {
    pub id: i64,
    pub name: String,
    pub wid: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkTask {
    pub id: i64,
    pub name: String,
    pub workspace_id: i64,
    pub project_id: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkWorkspace {
    pub id: i64,
    pub name: String,
    pub admin: bool,
    // Older cached responses may omit this. Missing IDs require conservative quota scoping.
    pub organization_id: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkTag {
    pub id: i64,
    pub name: String,
    pub workspace_id: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkCreateProject {
    pub name: String,
    pub workspace_id: i64,
    pub color: String,
    pub is_private: bool,
    pub active: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkCreateTag {
    pub name: String,
    pub workspace_id: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkRenameTag {
    pub name: String,
    pub workspace_id: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NetworkRenameProject {
    pub name: String,
}

impl From<TimeEntry> for NetworkTimeEntry {
    fn from(value: TimeEntry) -> Self {
        NetworkTimeEntry {
            id: value.id,
            description: value.description.to_string(),
            start: value.start,
            stop: value.stop,
            duration: value.duration,
            billable: value.billable,
            workspace_id: value.workspace_id,
            tags: Some(value.tags.clone()),
            project_id: value.project.map(|p| p.id),
            task_id: value.task.map(|t| t.id),
            created_with: value.created_with,
        }
    }
}

/// Only these whitelisted profile fields may reach the metadata cache.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct UserProfile {
    pub default_workspace_id: i64,
    pub email: String,
}

/// Metadata only. Bootstrap history and credentials are deliberately ignored.
#[derive(Deserialize)]
pub struct NetworkTimerContext {
    pub default_workspace_id: i64,
    pub email: Option<String>,
    pub projects: Option<Vec<NetworkProject>>,
    pub tasks: Option<Vec<NetworkTask>>,
    pub clients: Option<Vec<NetworkClient>>,
    pub workspaces: Option<Vec<NetworkWorkspace>>,
}

#[derive(Clone, Default)]
pub struct TimerContext {
    pub default_workspace_id: i64,
    pub projects: std::collections::HashMap<i64, crate::models::Project>,
    pub tasks: std::collections::HashMap<i64, crate::models::Task>,
    pub clients: std::collections::HashMap<i64, crate::models::Client>,
    pub workspaces: Vec<crate::models::Workspace>,
}

impl From<NetworkTimerContext> for TimerContext {
    fn from(value: NetworkTimerContext) -> Self {
        use crate::models::{Client, Project, Task, Workspace};
        use std::collections::HashMap;
        let clients: HashMap<_, _> = value
            .clients
            .unwrap_or_default()
            .into_iter()
            .map(|c| {
                (
                    c.id,
                    Client {
                        id: c.id,
                        name: c.name,
                        workspace_id: c.wid,
                    },
                )
            })
            .collect();
        let projects: HashMap<_, _> = value
            .projects
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                (
                    p.id,
                    Project {
                        id: p.id,
                        name: p.name,
                        workspace_id: p.workspace_id,
                        client: p.client_id.and_then(|id| clients.get(&id).cloned()),
                        is_private: p.is_private,
                        active: p.active,
                        at: p.at,
                        created_at: p.created_at,
                        color: p.color,
                        billable: p.billable,
                    },
                )
            })
            .collect();
        let tasks = value
            .tasks
            .unwrap_or_default()
            .into_iter()
            .filter_map(|t| {
                projects.get(&t.project_id).map(|project| {
                    (
                        t.id,
                        Task {
                            id: t.id,
                            name: t.name,
                            workspace_id: t.workspace_id,
                            project: project.clone(),
                        },
                    )
                })
            })
            .collect();
        let workspaces = value
            .workspaces
            .unwrap_or_default()
            .into_iter()
            .map(|w| Workspace {
                id: w.id,
                name: w.name,
                admin: w.admin,
            })
            .collect();
        Self {
            default_workspace_id: value.default_workspace_id,
            projects,
            tasks,
            clients,
            workspaces,
        }
    }
}

impl TimerContext {
    /// Adapt metadata for the existing configuration and project picker interfaces.
    pub fn into_entities(self) -> crate::models::Entities {
        crate::models::Entities {
            time_entries: Vec::new(),
            projects: self.projects,
            tasks: self.tasks,
            clients: self.clients,
            workspaces: self.workspaces,
            tags: Vec::new(),
        }
    }

    /// Hydration is for display only; mutations retain the original network identifiers.
    pub fn hydrate_time_entry(&self, entry: &NetworkTimeEntry) -> TimeEntry {
        TimeEntry {
            id: entry.id,
            description: entry.description.clone(),
            start: entry.start,
            stop: entry.stop,
            duration: entry.duration,
            billable: entry.billable,
            workspace_id: entry.workspace_id,
            tags: entry.tags.clone().unwrap_or_default(),
            project: entry
                .project_id
                .and_then(|id| self.projects.get(&id).cloned()),
            task: entry.task_id.and_then(|id| self.tasks.get(&id).cloned()),
            created_with: entry.created_with.clone(),
        }
    }
}

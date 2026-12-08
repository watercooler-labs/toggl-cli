use crate::api::client::ApiClient;
use crate::api::models::{NetworkTimeEntry, TimerContext};
use crate::models::{ResultWithDefaultError, Task};

/// Display metadata never replaces the raw entry used for mutations.
#[derive(Default)]
pub(super) struct EntryMetadata {
    pub context: TimerContext,
    projects_loaded: bool,
    tasks_loaded: bool,
}

impl EntryMetadata {
    pub async fn for_entry(
        api: &impl ApiClient,
        entry: &NetworkTimeEntry,
    ) -> ResultWithDefaultError<Self> {
        let mut metadata = Self::default();
        if entry.project_id.is_some() || entry.task_id.is_some() {
            metadata.load_projects(api).await?;
        }
        if entry.task_id.is_some() {
            metadata.load_tasks(api).await?;
        }
        if entry
            .project_id
            .is_some_and(|id| !metadata.context.projects.contains_key(&id))
            || entry
                .task_id
                .is_some_and(|id| !metadata.context.tasks.contains_key(&id))
        {
            metadata.refresh(api).await?;
        }
        Ok(metadata)
    }

    pub async fn refresh(&mut self, api: &impl ApiClient) -> ResultWithDefaultError<()> {
        if let Some(context) = api.refresh_timer_context().await? {
            self.context = context;
            self.projects_loaded = true;
            self.tasks_loaded = true;
        }
        Ok(())
    }

    pub async fn load_projects(&mut self, api: &impl ApiClient) -> ResultWithDefaultError<()> {
        if !self.projects_loaded {
            self.context.projects = api
                .get_projects()
                .await?
                .into_iter()
                .map(|p| (p.id, p.into_project(None)))
                .collect();
            self.projects_loaded = true;
        }
        Ok(())
    }

    pub async fn load_tasks(&mut self, api: &impl ApiClient) -> ResultWithDefaultError<()> {
        if !self.tasks_loaded {
            self.load_projects(api).await?;
            self.context.tasks = api
                .get_tasks()
                .await?
                .into_iter()
                .filter_map(|t| {
                    self.context.projects.get(&t.project_id).and_then(|p| {
                        (p.workspace_id == t.workspace_id).then(|| {
                            (
                                t.id,
                                Task {
                                    id: t.id,
                                    name: t.name,
                                    workspace_id: t.workspace_id,
                                    project: p.clone(),
                                },
                            )
                        })
                    })
                })
                .collect();
            self.tasks_loaded = true;
        }
        Ok(())
    }
}

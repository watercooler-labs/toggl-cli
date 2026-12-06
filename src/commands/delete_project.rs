use super::project_lookup::find_unique_project;
use crate::api::client::ApiClient;
use crate::models::ResultWithDefaultError;
use colored::Colorize;
use std::io::{self, Write};

pub struct DeleteProjectCommand;

impl DeleteProjectCommand {
    pub async fn execute(api_client: impl ApiClient, name: String) -> ResultWithDefaultError<()> {
        Self::execute_to(api_client, name, &mut io::stdout()).await
    }

    pub(crate) async fn execute_to(
        api_client: impl ApiClient,
        name: String,
        writer: &mut impl Write,
    ) -> ResultWithDefaultError<()> {
        let project = find_unique_project(&api_client, &name).await?;

        match project {
            None => writeln!(
                writer,
                "{}",
                format!("No project found with name '{name}'").yellow()
            ),
            Some(project) => {
                api_client
                    .delete_project(project.workspace_id, project.id)
                    .await?;
                writeln!(
                    writer,
                    "{}\n{}",
                    "Project deleted successfully".green(),
                    project.into_project(None)
                )
            }
        }
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;

        Ok(())
    }
}

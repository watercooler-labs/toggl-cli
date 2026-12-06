use super::project_lookup::find_unique_project;
use crate::api::client::ApiClient;
use crate::models::ResultWithDefaultError;
use colored::Colorize;
use std::io::{self, Write};

pub struct RenameProjectCommand;

impl RenameProjectCommand {
    pub async fn execute(
        api_client: impl ApiClient,
        old_name: String,
        new_name: String,
    ) -> ResultWithDefaultError<()> {
        Self::execute_to(api_client, old_name, new_name, &mut io::stdout()).await
    }

    pub(crate) async fn execute_to(
        api_client: impl ApiClient,
        old_name: String,
        new_name: String,
        writer: &mut impl Write,
    ) -> ResultWithDefaultError<()> {
        let project = find_unique_project(&api_client, &old_name).await?;

        match project {
            None => writeln!(
                writer,
                "{}",
                format!("No project found with name '{old_name}'").yellow()
            ),
            Some(project) => {
                let renamed = api_client
                    .rename_project(project.workspace_id, project.id, new_name)
                    .await?;
                writeln!(
                    writer,
                    "{}\n{}",
                    "Project renamed successfully".green(),
                    renamed
                )
            }
        }
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;

        Ok(())
    }
}

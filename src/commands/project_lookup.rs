use crate::api::client::ApiClient;
use crate::api::models::NetworkProject;
use crate::models::ResultWithDefaultError;

pub(super) async fn find_unique_project(
    api: &impl ApiClient,
    name: &str,
) -> ResultWithDefaultError<Option<NetworkProject>> {
    let mut matches = api
        .get_projects_fresh()
        .await?
        .into_iter()
        .filter(|project| project.name == name);
    let project = matches.next();
    // Neither API order nor randomized map order is a safe mutation selector.
    if matches.next().is_some() {
        return Err(Box::new(std::io::Error::other(format!(
            "Ambiguous project name '{name}': multiple projects match; use a specific workspace ID and project ID through the raw API"
        ))));
    }
    Ok(project)
}

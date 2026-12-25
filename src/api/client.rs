use std::{collections::HashMap, io};

use crate::credentials;
use crate::error;
use crate::models;
use crate::models::Entities;
use crate::models::Project;
use crate::models::Tag;
use crate::models::Task;
use crate::models::TimeEntry;
use crate::models::Workspace;
use async_trait::async_trait;
use base64::{engine::general_purpose, Engine as _};
use error::ApiError;
use jiff::{civil::Date, tz::Offset, Timestamp};
#[cfg(test)]
use mockall::automock;
use models::{ResultWithDefaultError, User};
use reqwest::Client;
use reqwest::{header, RequestBuilder};
use serde::{de, Serialize};
use serde_json::Value;

use super::cache::{CacheOptions, MetadataCache};
use super::models::NetworkClient;
use super::models::NetworkCreateProject;
use super::models::NetworkCreateTag;
use super::models::NetworkProject;
use super::models::NetworkRenameProject;
use super::models::NetworkRenameTag;
use super::models::NetworkTag;
use super::models::NetworkTask;
use super::models::NetworkTimeEntry;
use super::models::NetworkTimeEntryWithOwner;
use super::models::NetworkUpdateTimeEntry;
use super::models::NetworkWorkspace;
use super::models::UserProfile;
use super::models::{NetworkTimerContext, TimerContext};
use super::transport::{HttpError, RequestGate};

#[cfg_attr(test, automock)]
#[async_trait]
pub trait ApiClient {
    /// Authentication always bypasses the metadata cache.
    async fn get_user(&self) -> ResultWithDefaultError<User>;
    async fn get_user_profile(&self) -> ResultWithDefaultError<UserProfile>;
    async fn get_projects_fresh(&self) -> ResultWithDefaultError<Vec<NetworkProject>>;
    async fn get_tags_fresh(&self, workspace_id: i64) -> ResultWithDefaultError<Vec<Tag>>;
    /// Refresh only metadata actually served from an older cache snapshot.
    async fn refresh_timer_context(&self) -> ResultWithDefaultError<Option<TimerContext>>;

    /// Issues a raw request against the API and returns the JSON response,
    /// without mapping it into domain models. Used for debugging.
    /// Returns `None` when the response has an empty body (e.g. HTTP 204).
    async fn send_raw(
        &self,
        path: &str,
        method: &str,
        body: Option<Value>,
    ) -> ResultWithDefaultError<Option<Value>>;
    async fn get_entities(&self) -> ResultWithDefaultError<Entities>;

    /// Narrow metadata reads retain raw associations independently of display enrichment.
    async fn get_projects(&self) -> ResultWithDefaultError<Vec<NetworkProject>>;
    async fn get_tasks(&self) -> ResultWithDefaultError<Vec<NetworkTask>>;
    async fn get_clients(&self) -> ResultWithDefaultError<Vec<NetworkClient>>;

    async fn get_timer_context(&self) -> ResultWithDefaultError<TimerContext>;

    async fn get_time_entry_context(
        &self,
        entry: &NetworkTimeEntry,
    ) -> ResultWithDefaultError<TimerContext>;

    async fn get_time_entry(
        &self,
        id: i64,
    ) -> ResultWithDefaultError<Option<NetworkTimeEntryWithOwner>>;
    async fn update_network_time_entry(
        &self,
        time_entry: NetworkUpdateTimeEntry,
    ) -> ResultWithDefaultError<i64>;

    async fn get_time_entry_history(&self) -> ResultWithDefaultError<Vec<NetworkTimeEntry>>;
    async fn get_current_time_entry(&self) -> ResultWithDefaultError<Option<NetworkTimeEntry>>;
    async fn stop_time_entry(
        &self,
        workspace_id: i64,
        time_entry_id: i64,
    ) -> ResultWithDefaultError<NetworkTimeEntry>;
    async fn create_network_time_entry(
        &self,
        time_entry: NetworkTimeEntry,
    ) -> ResultWithDefaultError<i64>;

    async fn create_time_entry(&self, time_entry: TimeEntry) -> ResultWithDefaultError<i64>;
    async fn get_time_entries_filtered(
        &self,
        since: Option<String>,
        until: Option<String>,
    ) -> ResultWithDefaultError<Vec<TimeEntry>>;
    async fn delete_time_entry(
        &self,
        workspace_id: i64,
        time_entry_id: i64,
    ) -> ResultWithDefaultError<()>;

    async fn create_project(
        &self,
        workspace_id: i64,
        name: String,
        color: String,
    ) -> ResultWithDefaultError<Project>;

    async fn delete_project(
        &self,
        workspace_id: i64,
        project_id: i64,
    ) -> ResultWithDefaultError<()>;

    async fn rename_project(
        &self,
        workspace_id: i64,
        project_id: i64,
        new_name: String,
    ) -> ResultWithDefaultError<Project>;

    async fn get_tags(&self, workspace_id: i64) -> ResultWithDefaultError<Vec<Tag>>;

    async fn create_tag(&self, workspace_id: i64, name: String) -> ResultWithDefaultError<Tag>;

    async fn delete_tag(&self, workspace_id: i64, tag_id: i64) -> ResultWithDefaultError<()>;

    async fn rename_tag(
        &self,
        workspace_id: i64,
        tag_id: i64,
        new_name: String,
    ) -> ResultWithDefaultError<Tag>;
}

pub struct V9ApiClient {
    http_client: Client,
    base_url: String,
    cache: MetadataCache,
    gate: RequestGate,
}

// Toggl requires start_date and end_date together. Both end_date and the
// standalone before filter stop at midnight, so include the last day by
// advancing the cutoff only when we supply it ourselves.
fn time_entry_params(
    since: Option<String>,
    until: Option<String>,
) -> ResultWithDefaultError<Vec<(&'static str, String)>> {
    let invalid = |message: String| -> Box<dyn std::error::Error + Send> {
        Box::new(io::Error::new(io::ErrorKind::InvalidInput, message))
    };
    let parse = |flag: &str, value: &str| {
        Date::strptime("%F", value)
            .map_err(|_| invalid(format!("{flag} requires a valid date (YYYY-MM-DD)")))
    };
    let next_day = |day: Date| {
        day.tomorrow()
            .map_err(|_| invalid(format!("--until must be earlier than {day}")))
    };
    let (start, end) = match (since, until) {
        (None, None) => return Ok(vec![]),
        (Some(start), Some(end)) => (start, end),
        (Some(start), None) => {
            let start = parse("--since", &start)?;
            let today = Offset::UTC.to_datetime(Timestamp::now()).date();
            if start > today {
                return Err(invalid(format!(
                    "--since is after today ({today} UTC); supply --until for a future range"
                )));
            }
            (start.to_string(), next_day(today)?.to_string())
        }
        (None, Some(end)) => {
            let end = parse("--until", &end)?;
            return Ok(vec![("before", next_day(end)?.to_string())]);
        }
    };
    Ok(vec![("start_date", start), ("end_date", end)])
}

impl V9ApiClient {
    async fn get_time_entries(
        &self,
        params: &[(&str, String)],
    ) -> ResultWithDefaultError<Vec<NetworkTimeEntry>> {
        let url = format!("{}/me/time_entries", self.base_url);
        self.send(self.http_client.get(url).query(params)).await
    }

    async fn get_workspaces(&self) -> ResultWithDefaultError<Vec<NetworkWorkspace>> {
        let url = format!("{}/me/workspaces", self.base_url);
        let workspaces: Vec<NetworkWorkspace> = self.cached_get("workspaces", url, false).await?;
        self.gate.observe_workspaces(&workspaces).await?;
        Ok(workspaces)
    }

    async fn get_workspace_tags(
        &self,
        workspace_id: i64,
    ) -> ResultWithDefaultError<Vec<NetworkTag>> {
        let url = format!("{}/workspaces/{}/tags", self.base_url, workspace_id);
        self.cached_get(&format!("tags:{workspace_id}"), url, false)
            .await
    }

    pub fn from_credentials(
        credentials: credentials::Credentials,
        proxy: Option<String>,
    ) -> ResultWithDefaultError<V9ApiClient> {
        Self::with_cache_options(credentials, proxy, CacheOptions::default())
    }

    pub fn with_cache_options(
        credentials: credentials::Credentials,
        proxy: Option<String>,
        options: CacheOptions,
    ) -> ResultWithDefaultError<V9ApiClient> {
        let cache = MetadataCache::new(BASE_URL, &credentials.api_token, options);
        let auth_string = credentials.api_token + ":api_token";
        let header_content =
            "Basic ".to_string() + general_purpose::STANDARD.encode(auth_string).as_str();
        let mut headers = header::HeaderMap::new();
        let mut auth_header = header::HeaderValue::from_str(header_content.as_str())
            .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
        auth_header.set_sensitive(true);
        headers.insert(header::AUTHORIZATION, auth_header);

        let base_client = Client::builder()
            .default_headers(headers)
            .connect_timeout(std::time::Duration::from_secs(10))
            .timeout(std::time::Duration::from_secs(RAW_REQUEST_TIMEOUT_SECS));
        let http_client = {
            if let Some(proxy) = proxy {
                base_client.proxy(
                    reqwest::Proxy::all(proxy)
                        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?,
                )
            } else {
                base_client
            }
        }
        .build()
        .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
        let api_client = Self {
            http_client,
            base_url: BASE_URL.to_string(),
            gate: RequestGate::new(cache.request_state_directory()),
            cache,
        };
        Ok(api_client)
    }

    pub async fn clear_cache(&self) -> ResultWithDefaultError<()> {
        self.cache.clear().await.map_err(|e| Box::new(e) as _)
    }

    async fn cached_get<T: de::DeserializeOwned + Serialize>(
        &self,
        key: &str,
        url: String,
        fresh: bool,
    ) -> ResultWithDefaultError<T> {
        if !self.cache.enabled() {
            return self.get(url).await;
        }
        let mut cache = self.cache.lock().await;
        if !fresh {
            if let Some(value) = cache.get(key) {
                return Ok(value);
            }
        }
        let value: T = self.get(url).await?;
        cache.put(key, &value);
        cache.persist();
        Ok(value)
    }

    async fn get<T: de::DeserializeOwned>(&self, url: String) -> ResultWithDefaultError<T> {
        self.send::<T>(self.http_client.get(url)).await
    }

    async fn send_raw_request(
        &self,
        path: &str,
        method: &str,
        body: Option<Value>,
    ) -> ResultWithDefaultError<Option<Value>> {
        let url = resolve_url(&self.base_url, path)?;
        let method = method.to_uppercase().parse::<reqwest::Method>().map_err(
            |_| -> Box<dyn std::error::Error + Send> {
                Box::new(std::io::Error::other(format!(
                    "invalid HTTP method: {method}"
                )))
            },
        )?;
        let mutating = !matches!(
            method,
            reqwest::Method::GET | reqwest::Method::HEAD | reqwest::Method::OPTIONS
        );
        let mut cache = if mutating {
            Some(self.cache.lock().await)
        } else {
            None
        };
        if let Some(cache) = &mut cache {
            // Raw requests can change arbitrary resources, including through absolute URLs.
            // Reports POSTs are queries, not mutations.
            let report_query = method == reqwest::Method::POST
                && reqwest::Url::parse(&url)
                    .is_ok_and(|url| url.path().starts_with("/reports/api/"));
            if !report_query {
                cache.invalidate_all();
                cache.persist();
            }
        }
        let request = self.http_client.request(method, url);
        let request = match body {
            Some(body) => request.json(&body),
            None => request,
        };
        let response = self
            .gate
            .send(
                &self.http_client,
                request.timeout(std::time::Duration::from_secs(RAW_REQUEST_TIMEOUT_SECS)),
            )
            .await?;
        let status = response.status();
        let headers = response.headers().clone();
        let text = match response.text().await {
            Ok(text) => text,
            Err(error) => {
                return Err(Box::new(std::io::Error::other(format!(
                    "failed to read response body (HTTP {status}): {error}"
                ))))
            }
        };
        if !status.is_success() {
            return Err(Box::new(HttpError::new(status, &headers, &text)));
        }
        if text.trim().is_empty() {
            return Ok(None);
        }
        match serde_json::from_str::<Value>(&text) {
            Ok(value) => Ok(Some(value)),
            Err(_) => Err(Box::new(std::io::Error::other(format!(
                "API returned non-JSON response (HTTP {status}): {}",
                text.chars().take(512).collect::<String>()
            )))),
        }
    }

    async fn put<T: de::DeserializeOwned, Body: Serialize>(
        &self,
        url: String,
        body: &Body,
    ) -> ResultWithDefaultError<T> {
        self.mutate(self.http_client.put(&url).json(body), &url)
            .await?
            .json::<T>()
            .await
            .map_err(|_| Box::new(ApiError::Deserialization) as _)
    }

    async fn post<T: de::DeserializeOwned, Body: Serialize>(
        &self,
        url: String,
        body: &Body,
    ) -> ResultWithDefaultError<T> {
        self.mutate(self.http_client.post(&url).json(body), &url)
            .await?
            .json::<T>()
            .await
            .map_err(|_| Box::new(ApiError::Deserialization) as _)
    }

    async fn mutate(
        &self,
        request: RequestBuilder,
        url: &str,
    ) -> ResultWithDefaultError<reqwest::Response> {
        let mut cache = self.cache.lock().await;
        let path = reqwest::Url::parse(url)
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;
        let parts = path.path().split('/').collect::<Vec<_>>();
        if parts.contains(&"projects") {
            cache.invalidate(&["projects", "tasks"]);
        } else if parts.contains(&"tags") || parts.contains(&"time_entries") {
            cache.invalidate_tags();
        } else {
            cache.invalidate_all();
        }
        // Invalidate even on ambiguous failures. Hold the lock through the mutation so an
        // older in-flight refresh cannot repopulate the cache after the write.
        cache.persist();
        self.checked_response(request).await
    }

    async fn checked_response(
        &self,
        request: RequestBuilder,
    ) -> ResultWithDefaultError<reqwest::Response> {
        let response = self.gate.send(&self.http_client, request).await?;
        Self::check_response_status(response).await
    }

    async fn check_response_status(
        response: reqwest::Response,
    ) -> ResultWithDefaultError<reqwest::Response> {
        let status = response.status();
        if !status.is_success() {
            let headers = response.headers().clone();
            let body = response
                .text()
                .await
                .map_err(|err| Box::new(err) as Box<dyn std::error::Error + Send>)?;
            return Err(Box::new(HttpError::new(status, &headers, &body)));
        }
        Ok(response)
    }

    async fn send<T: de::DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> ResultWithDefaultError<T> {
        self.checked_response(request)
            .await?
            .json::<T>()
            .await
            .map_err(|_| Box::new(ApiError::Deserialization) as Box<dyn std::error::Error + Send>)
    }

    async fn delete(&self, url: String) -> ResultWithDefaultError<()> {
        self.mutate(self.http_client.delete(&url), &url).await?;
        Ok(())
    }
}

#[async_trait]
impl ApiClient for V9ApiClient {
    async fn get_projects(&self) -> ResultWithDefaultError<Vec<NetworkProject>> {
        let url = format!("{}/me/projects", self.base_url);
        self.cached_get("projects", url, false).await
    }

    async fn get_clients(&self) -> ResultWithDefaultError<Vec<NetworkClient>> {
        let url = format!("{}/me/clients", self.base_url);
        self.cached_get("clients", url, false).await
    }

    async fn get_tasks(&self) -> ResultWithDefaultError<Vec<NetworkTask>> {
        let url = format!("{}/me/tasks", self.base_url);
        self.cached_get("tasks", url, false).await
    }

    async fn get_user(&self) -> ResultWithDefaultError<User> {
        self.get(format!("{}/me", self.base_url)).await
    }

    async fn get_user_profile(&self) -> ResultWithDefaultError<UserProfile> {
        self.cached_get("profile", format!("{}/me", self.base_url), false)
            .await
    }

    async fn get_projects_fresh(&self) -> ResultWithDefaultError<Vec<NetworkProject>> {
        self.cached_get("projects", format!("{}/me/projects", self.base_url), true)
            .await
    }

    async fn get_tags_fresh(&self, workspace_id: i64) -> ResultWithDefaultError<Vec<Tag>> {
        self.cached_get(
            &format!("tags:{workspace_id}"),
            format!("{}/workspaces/{workspace_id}/tags", self.base_url),
            true,
        )
        .await
    }

    async fn refresh_timer_context(&self) -> ResultWithDefaultError<Option<TimerContext>> {
        if !self.cache.enabled() {
            return Ok(None);
        }
        {
            let mut cache = self.cache.lock().await;
            if !cache.has_cached_reads() {
                return Ok(None);
            }
            cache.invalidate(&[
                "projects",
                "tasks",
                "clients",
                "workspaces",
                "default-workspace",
            ]);
            cache.persist();
        }
        self.get_timer_context().await.map(Some)
    }

    async fn send_raw(
        &self,
        path: &str,
        method: &str,
        body: Option<Value>,
    ) -> ResultWithDefaultError<Option<Value>> {
        self.send_raw_request(path, method, body).await
    }

    async fn get_timer_context(&self) -> ResultWithDefaultError<TimerContext> {
        if !self.cache.enabled() {
            let context: NetworkTimerContext = self
                .get(format!("{}/me?with_related_data=true", self.base_url))
                .await?;
            self.gate
                .observe_workspaces(context.workspaces.as_deref().unwrap_or_default())
                .await?;
            return Ok(context.into());
        }
        let mut cache = self.cache.lock().await;
        if let (
            Some(default_workspace_id),
            Some(projects),
            Some(tasks),
            Some(clients),
            Some(workspaces),
        ) = (
            cache.get("default-workspace"),
            cache.get("projects"),
            cache.get("tasks"),
            cache.get("clients"),
            cache.get::<Vec<NetworkWorkspace>>("workspaces"),
        ) {
            self.gate.observe_workspaces(&workspaces).await?;
            return Ok(NetworkTimerContext {
                default_workspace_id,
                email: None,
                projects: Some(projects),
                tasks: Some(tasks),
                clients: Some(clients),
                workspaces: Some(workspaces),
            }
            .into());
        }
        let context: NetworkTimerContext = self
            .send(
                self.http_client
                    .get(format!("{}/me", self.base_url))
                    .query(&[("with_related_data", "true")]),
            )
            .await?;
        self.gate
            .observe_workspaces(context.workspaces.as_deref().unwrap_or_default())
            .await?;
        cache.put("default-workspace", &context.default_workspace_id);
        cache.put("projects", &context.projects.as_deref().unwrap_or_default());
        cache.put("tasks", &context.tasks.as_deref().unwrap_or_default());
        cache.put("clients", &context.clients.as_deref().unwrap_or_default());
        cache.put(
            "workspaces",
            &context.workspaces.as_deref().unwrap_or_default(),
        );
        if let Some(email) = &context.email {
            cache.put(
                "profile",
                &UserProfile {
                    default_workspace_id: context.default_workspace_id,
                    email: email.clone(),
                },
            );
        }
        cache.persist();
        Ok(context.into())
    }

    /// Unassigned timers need no metadata; assigned timers share the bootstrap display context.
    async fn get_time_entry_context(
        &self,
        entry: &NetworkTimeEntry,
    ) -> ResultWithDefaultError<TimerContext> {
        if entry.project_id.is_some() || entry.task_id.is_some() {
            let mut context = self.get_timer_context().await?;
            if entry
                .project_id
                .is_some_and(|id| !context.projects.contains_key(&id))
                || entry
                    .task_id
                    .is_some_and(|id| !context.tasks.contains_key(&id))
            {
                if let Some(refreshed) = self.refresh_timer_context().await? {
                    context = refreshed;
                }
            }
            Ok(context)
        } else {
            Ok(TimerContext {
                default_workspace_id: entry.workspace_id,
                ..Default::default()
            })
        }
    }

    async fn get_time_entry(
        &self,
        id: i64,
    ) -> ResultWithDefaultError<Option<NetworkTimeEntryWithOwner>> {
        let response = self
            .gate
            .send(
                &self.http_client,
                self.http_client
                    .get(format!("{}/me/time_entries/{id}", self.base_url)),
            )
            .await?;
        if response.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Self::check_response_status(response)
            .await?
            .json::<NetworkTimeEntryWithOwner>()
            .await
            .map(Some)
            .map_err(|_| Box::new(ApiError::Deserialization) as Box<dyn std::error::Error + Send>)
    }

    async fn update_network_time_entry(
        &self,
        time_entry: NetworkUpdateTimeEntry,
    ) -> ResultWithDefaultError<i64> {
        let url = format!(
            "{}/workspaces/{}/time_entries/{}",
            self.base_url, time_entry.entry.workspace_id, time_entry.entry.id
        );
        let updated: NetworkTimeEntry = self.put(url, &time_entry).await?;
        Ok(updated.id)
    }

    async fn get_time_entry_history(&self) -> ResultWithDefaultError<Vec<NetworkTimeEntry>> {
        self.get_time_entries(&[]).await
    }

    async fn get_current_time_entry(&self) -> ResultWithDefaultError<Option<NetworkTimeEntry>> {
        self.get(format!("{}/me/time_entries/current", self.base_url))
            .await
    }

    async fn stop_time_entry(
        &self,
        workspace_id: i64,
        time_entry_id: i64,
    ) -> ResultWithDefaultError<NetworkTimeEntry> {
        let url = format!(
            "{}/workspaces/{}/time_entries/{}/stop",
            self.base_url, workspace_id, time_entry_id
        );
        self.send(self.http_client.patch(url)).await
    }

    async fn create_network_time_entry(
        &self,
        time_entry: NetworkTimeEntry,
    ) -> ResultWithDefaultError<i64> {
        let url = format!("{}/time_entries", self.base_url);
        let network_time_entry = self
            .post::<NetworkTimeEntry, NetworkTimeEntry>(url, &time_entry)
            .await?;
        Ok(network_time_entry.id)
    }

    async fn create_time_entry(&self, time_entry: TimeEntry) -> ResultWithDefaultError<i64> {
        self.create_network_time_entry(time_entry.into()).await
    }

    async fn delete_time_entry(
        &self,
        workspace_id: i64,
        time_entry_id: i64,
    ) -> ResultWithDefaultError<()> {
        let url = format!(
            "{}/workspaces/{}/time_entries/{}",
            self.base_url, workspace_id, time_entry_id
        );
        self.delete(url).await
    }

    async fn create_project(
        &self,
        workspace_id: i64,
        name: String,
        color: String,
    ) -> ResultWithDefaultError<Project> {
        let url = format!("{}/workspaces/{}/projects", self.base_url, workspace_id);
        let body = NetworkCreateProject {
            name,
            workspace_id,
            color,
            is_private: false,
            active: true,
        };
        let network_project = self
            .post::<NetworkProject, NetworkCreateProject>(url, &body)
            .await?;
        Ok(Project {
            id: network_project.id,
            name: network_project.name,
            workspace_id: network_project.workspace_id,
            client: None,
            is_private: network_project.is_private,
            active: network_project.active,
            at: network_project.at,
            created_at: network_project.created_at,
            color: network_project.color,
            billable: network_project.billable,
        })
    }

    async fn delete_project(
        &self,
        workspace_id: i64,
        project_id: i64,
    ) -> ResultWithDefaultError<()> {
        let url = format!(
            "{}/workspaces/{}/projects/{}",
            self.base_url, workspace_id, project_id
        );
        self.delete(url).await
    }

    async fn rename_project(
        &self,
        workspace_id: i64,
        project_id: i64,
        new_name: String,
    ) -> ResultWithDefaultError<Project> {
        let url = format!(
            "{}/workspaces/{}/projects/{}",
            self.base_url, workspace_id, project_id
        );
        let body = NetworkRenameProject { name: new_name };
        let network_project = self
            .put::<NetworkProject, NetworkRenameProject>(url, &body)
            .await?;
        Ok(network_project.into_project(None))
    }

    async fn get_tags(&self, workspace_id: i64) -> ResultWithDefaultError<Vec<Tag>> {
        let network_tags = self.get_workspace_tags(workspace_id).await?;
        Ok(network_tags
            .into_iter()
            .map(|t| Tag {
                id: t.id,
                name: t.name,
                workspace_id: t.workspace_id,
            })
            .collect())
    }

    async fn create_tag(&self, workspace_id: i64, name: String) -> ResultWithDefaultError<Tag> {
        let url = format!("{}/workspaces/{}/tags", self.base_url, workspace_id);
        let body = NetworkCreateTag { name, workspace_id };
        let network_tag = self
            .post::<NetworkTag, NetworkCreateTag>(url, &body)
            .await?;
        Ok(Tag {
            id: network_tag.id,
            name: network_tag.name,
            workspace_id: network_tag.workspace_id,
        })
    }

    async fn delete_tag(&self, workspace_id: i64, tag_id: i64) -> ResultWithDefaultError<()> {
        let url = format!(
            "{}/workspaces/{}/tags/{}",
            self.base_url, workspace_id, tag_id
        );
        self.delete(url).await
    }

    async fn rename_tag(
        &self,
        workspace_id: i64,
        tag_id: i64,
        new_name: String,
    ) -> ResultWithDefaultError<Tag> {
        let url = format!(
            "{}/workspaces/{}/tags/{}",
            self.base_url, workspace_id, tag_id
        );
        let body = NetworkRenameTag {
            name: new_name,
            workspace_id,
        };
        let network_tag = self.put::<NetworkTag, NetworkRenameTag>(url, &body).await?;
        Ok(Tag {
            id: network_tag.id,
            name: network_tag.name,
            workspace_id: network_tag.workspace_id,
        })
    }

    async fn get_time_entries_filtered(
        &self,
        since: Option<String>,
        until: Option<String>,
    ) -> ResultWithDefaultError<Vec<TimeEntry>> {
        let params = time_entry_params(since, until)?;
        let (network_entries, network_projects, network_tasks, network_clients) = tokio::join!(
            self.get_time_entries(&params),
            self.get_projects(),
            self.get_tasks(),
            self.get_clients(),
        );

        let clients: HashMap<i64, crate::models::Client> = network_clients?
            .into_iter()
            .map(|c| {
                (
                    c.id,
                    crate::models::Client {
                        id: c.id,
                        name: c.name,
                        workspace_id: c.wid,
                    },
                )
            })
            .collect();

        let projects: HashMap<i64, Project> = network_projects?
            .into_iter()
            .map(|p| {
                (
                    p.id,
                    Project {
                        id: p.id,
                        name: p.name.clone(),
                        workspace_id: p.workspace_id,
                        client: clients.get(&p.client_id.unwrap_or(-1)).cloned(),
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

        let tasks: HashMap<i64, Task> = network_tasks?
            .into_iter()
            .filter_map(|t| {
                projects.get(&t.project_id).map(|project| {
                    (
                        t.id,
                        Task {
                            id: t.id,
                            name: t.name,
                            project: project.clone(),
                            workspace_id: t.workspace_id,
                        },
                    )
                })
            })
            .collect();

        let entries = network_entries?
            .into_iter()
            .map(|te| TimeEntry {
                id: te.id,
                description: te.description,
                start: te.start,
                stop: te.stop,
                duration: te.duration,
                billable: te.billable,
                workspace_id: te.workspace_id,
                tags: te.tags.unwrap_or_default(),
                project: projects.get(&te.project_id.unwrap_or(-1)).cloned(),
                task: tasks.get(&te.task_id.unwrap_or(-1)).cloned(),
                ..Default::default()
            })
            .collect();

        Ok(entries)
    }

    async fn get_entities(&self) -> ResultWithDefaultError<Entities> {
        let (
            network_time_entries,
            network_projects,
            network_tasks,
            network_clients,
            network_workspaces,
        ) = tokio::join!(
            self.get_time_entry_history(),
            self.get_projects(),
            self.get_tasks(),
            self.get_clients(),
            self.get_workspaces(),
        );

        let clients: HashMap<i64, crate::models::Client> = network_clients?
            .iter()
            .map(|c| {
                (
                    c.id,
                    crate::models::Client {
                        id: c.id,
                        name: c.name.clone(),
                        workspace_id: c.wid,
                    },
                )
            })
            .collect();

        let projects: HashMap<i64, Project> = network_projects?
            .iter()
            .map(|p| {
                (
                    p.id,
                    Project {
                        id: p.id,
                        name: p.name.clone(),
                        workspace_id: p.workspace_id,
                        client: clients.get(&p.client_id.unwrap_or(-1)).cloned(),
                        is_private: p.is_private,
                        active: p.active,
                        at: p.at,
                        created_at: p.created_at,
                        color: p.color.clone(),
                        billable: p.billable,
                    },
                )
            })
            .collect();

        let tasks: HashMap<i64, Task> = network_tasks?
            .into_iter()
            .filter_map(|t| {
                projects.get(&t.project_id).map(|project| {
                    (
                        t.id,
                        Task {
                            id: t.id,
                            name: t.name,
                            project: project.clone(),
                            workspace_id: t.workspace_id,
                        },
                    )
                })
            })
            .collect();

        let time_entries = network_time_entries?
            .iter()
            .map(|te| TimeEntry {
                id: te.id,
                description: te.description.clone(),
                start: te.start,
                stop: te.stop,
                duration: te.duration,
                billable: te.billable,
                workspace_id: te.workspace_id,
                tags: te.tags.clone().unwrap_or_default(),
                project: projects.get(&te.project_id.unwrap_or(-1)).cloned(),
                task: tasks.get(&te.task_id.unwrap_or(-1)).cloned(),
                ..Default::default()
            })
            .collect();

        let workspaces = network_workspaces?
            .iter()
            .map(|w| Workspace {
                id: w.id,
                name: w.name.clone(),
                admin: w.admin,
            })
            .collect();

        Ok(Entities {
            time_entries,
            projects,
            tasks,
            clients,
            workspaces,
            tags: Vec::new(),
        })
    }
}

#[cfg(test)]
mod http_tests;

pub const BASE_URL: &str = "https://track.toggl.com/api/v9";
const ALLOWED_RAW_HOSTS: &[&str] = &["api.track.toggl.com"];
const RAW_REQUEST_TIMEOUT_SECS: u64 = 30;

/// Resolves the path argument of the raw API command into a full URL.
/// Relative paths are joined onto the client's base URL and validated;
/// absolute URLs are allowed only over https and when their host is on the
/// allowlist (e.g. the reports API at `https://api.track.toggl.com/reports/api/v3`).
fn resolve_url(base_url: &str, path: &str) -> ResultWithDefaultError<String> {
    if path.starts_with("http://") || path.starts_with("https://") {
        let url = reqwest::Url::parse(path).map_err(|_| -> Box<dyn std::error::Error + Send> {
            Box::new(std::io::Error::other(format!("invalid URL: {path}")))
        })?;
        // The request carries the API token, so never send it in the clear.
        if url.scheme() != "https" {
            return Err(Box::new(std::io::Error::other(format!(
                "URL scheme {:?} is not allowed; use https://",
                url.scheme()
            ))));
        }
        if !ALLOWED_RAW_HOSTS.contains(&url.host_str().unwrap_or("")) {
            return Err(Box::new(std::io::Error::other(format!(
                "URL host {:?} is not allowed; only {} URLs are supported",
                url.host_str().unwrap_or(""),
                ALLOWED_RAW_HOSTS.join(", ")
            ))));
        }
        return Ok(path.to_string());
    }
    if !path.starts_with('/') || path.starts_with("//") {
        return Err(Box::new(std::io::Error::other(format!(
            "invalid API path \"{path}\": expected a path starting with a single '/', \
             e.g. \"/me/time_entries/current\""
        ))));
    }
    let joined = format!("{base_url}{path}");
    reqwest::Url::parse(&joined).map_err(|_| -> Box<dyn std::error::Error + Send> {
        Box::new(std::io::Error::other(format!(
            "invalid API path \"{path}\": not a valid URL"
        )))
    })?;
    Ok(joined)
}

#[cfg(test)]
mod raw_url_tests {
    use super::resolve_url;
    use tokio_test::assert_err;

    const BASE_URL: &str = "https://track.toggl.com/api/v9";

    #[test]
    fn joins_relative_path() {
        assert_eq!(
            resolve_url(BASE_URL, "/me/time_entries/current").unwrap(),
            format!("{BASE_URL}/me/time_entries/current")
        );
    }

    #[test]
    fn rejects_path_without_leading_slash() {
        assert_err!(resolve_url(BASE_URL, "me/time_entries"));
    }

    #[test]
    fn rejects_double_slash_path() {
        assert_err!(resolve_url(BASE_URL, "//evil.com/me"));
    }

    #[test]
    fn allows_allowed_host_url() {
        assert_eq!(
            resolve_url(
                BASE_URL,
                "https://api.track.toggl.com/reports/api/v3/search/time_entries"
            )
            .unwrap(),
            "https://api.track.toggl.com/reports/api/v3/search/time_entries"
        );
    }

    #[test]
    fn rejects_plain_http_url() {
        assert_err!(resolve_url(
            BASE_URL,
            "http://api.track.toggl.com/reports/api/v3/search/time_entries"
        ));
    }

    #[test]
    fn rejects_other_host_url() {
        assert_err!(resolve_url(BASE_URL, "https://example.com/me"));
    }

    #[test]
    fn percent_encodes_odd_characters_in_relative_paths() {
        // The url crate percent-encodes instead of rejecting; reqwest applies
        // the same encoding when the path is joined for the request.
        let url = resolve_url(BASE_URL, "/me/time entries").unwrap();
        assert!(url.ends_with("/me/time entries"));
    }
}

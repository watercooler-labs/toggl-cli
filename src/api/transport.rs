//! Shared request pacing and server-directed cooldowns. Never replay a request.
mod scope;

use super::{cache::open_lock, models::NetworkWorkspace};
use crate::{error::ApiError, models::ResultWithDefaultError};
use reqwest::{header::HeaderMap, Client, Request, RequestBuilder, Response, StatusCode};
use scope::{request_scope, Scope};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Write,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{Mutex, MutexGuard};

// Toggl recommends backing off for a few minutes on 429. A confirmed hourly
// quota exhaustion without reset metadata must not become a tight retry loop.
const BURST_BACKOFF_SECS: u64 = 180;
const QUOTA_BACKOFF_SECS: u64 = 3600;

#[derive(Debug)]
pub struct HttpError {
    pub status: StatusCode,
    pub body: String,
    pub remaining: Option<i64>,
    pub resets_in: Option<u64>,
    pub retry_after: Option<u64>,
}

impl HttpError {
    pub fn new(status: StatusCode, headers: &HeaderMap, body: &str) -> Self {
        Self {
            status,
            body: body.chars().take(512).collect(),
            remaining: header_number(headers, "x-toggl-quota-remaining"),
            resets_in: header_number(headers, "x-toggl-quota-resets-in"),
            retry_after: retry_after(headers),
        }
    }

    pub fn quota_exhausted(&self) -> bool {
        let body = self.body.to_ascii_lowercase();
        let exhausted_message = body.contains("quota")
            && ["exceeded", "exhausted", "reached"]
                .iter()
                .any(|word| body.contains(word));
        self.status == StatusCode::PAYMENT_REQUIRED
            && (self.remaining.is_some_and(|remaining| remaining <= 0) || exhausted_message)
    }

    fn quota_delay(&self) -> Option<u64> {
        let depleted = self.quota_exhausted()
            || ((self.status.is_success() || self.status == StatusCode::TOO_MANY_REQUESTS)
                && self.remaining.is_some_and(|remaining| remaining <= 0));
        depleted.then(|| {
            self.resets_in
                .into_iter()
                .chain(self.retry_after)
                .max()
                .unwrap_or(QUOTA_BACKOFF_SECS)
        })
    }

    fn burst_delay(&self) -> Option<u64> {
        (self.status == StatusCode::TOO_MANY_REQUESTS)
            .then(|| self.retry_after.unwrap_or(BURST_BACKOFF_SECS))
    }

    fn retry_delay(&self) -> Option<u64> {
        self.quota_delay()
            .into_iter()
            .chain(self.burst_delay())
            .max()
    }
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "HTTP {}: {}",
            self.status,
            if self.body.trim().is_empty() {
                "empty response body"
            } else {
                &self.body
            }
        )?;
        if self.quota_exhausted() {
            write!(
                f,
                "\nAPI quota exhausted; retry in {}s",
                self.retry_delay().unwrap_or(QUOTA_BACKOFF_SECS)
            )?;
        } else if self.status == StatusCode::TOO_MANY_REQUESTS {
            write!(
                f,
                "\nRate limited; retry in {}s",
                self.retry_delay().unwrap_or(BURST_BACKOFF_SECS)
            )?;
        }
        Ok(())
    }
}
impl std::error::Error for HttpError {}

fn header_number<T: std::str::FromStr>(headers: &HeaderMap, name: &str) -> Option<T> {
    headers.get(name)?.to_str().ok()?.parse().ok()
}

fn retry_after(headers: &HeaderMap) -> Option<u64> {
    let value = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    value.parse().ok().or_else(|| {
        httpdate::parse_http_date(value).ok().map(|date| {
            // Round up so subsecond truncation never resumes a request early.
            let duration = date.duration_since(SystemTime::now()).unwrap_or_default();
            duration.as_secs() + u64::from(duration.subsec_nanos() > 0)
        })
    })
}

#[derive(Default, Serialize, Deserialize)]
struct State {
    last_request_ms: u64,
    cooldowns: HashMap<String, Cooldown>,
    #[serde(default)]
    workspace_organizations: HashMap<i64, i64>,
}

#[derive(Serialize, Deserialize)]
struct Cooldown {
    until_ms: u64,
    status: u16,
}

impl Cooldown {
    fn remaining_secs(&self, now: u64) -> Option<u64> {
        // A limit can expire between loading state and checking it. Never subtract
        // an already-expired timestamp or report an active zero-second cooldown.
        self.until_ms
            .checked_sub(now)
            .filter(|ms| *ms > 0)
            .map(|ms| ms.div_ceil(1000))
    }
}

impl State {
    fn cooldown(&self, scope: Scope) -> Option<&Cooldown> {
        let scope = scope.resolve(&self.workspace_organizations);
        self.cooldowns
            .iter()
            .filter(|(key, _)| {
                scope.may_share_quota(Scope::from_key(key).resolve(&self.workspace_organizations))
            })
            // Overlapping quota/burst limits must honor the longest active delay.
            .map(|(_, cooldown)| cooldown)
            .max_by_key(|cooldown| cooldown.until_ms)
    }

    fn insert_cooldown(&mut self, key: String, cooldown: Cooldown) {
        if self
            .cooldowns
            .get(&key)
            .is_none_or(|old| old.until_ms < cooldown.until_ms)
        {
            self.cooldowns.insert(key, cooldown);
        }
    }

    fn record_response(&mut self, scope: Scope, response: &HttpError) {
        if let Some(seconds) = response.burst_delay() {
            self.insert_cooldown(
                "*".into(),
                Cooldown {
                    until_ms: now_ms().saturating_add(seconds.saturating_mul(1000)),
                    status: 429,
                },
            );
        }
        if let Some(seconds) = response.quota_delay() {
            let key = scope.resolve(&self.workspace_organizations).key();
            self.insert_cooldown(
                key,
                Cooldown {
                    until_ms: now_ms().saturating_add(seconds.saturating_mul(1000)),
                    status: 402,
                },
            );
        }
    }

    fn promote_workspace_cooldowns(&mut self) {
        for key in self.cooldowns.keys().cloned().collect::<Vec<_>>() {
            let scope = Scope::from_key(&key);
            let resolved = scope.resolve(&self.workspace_organizations);
            if matches!(scope, Scope::Workspace(_)) && scope != resolved {
                let cooldown = self.cooldowns.remove(&key).unwrap();
                self.insert_cooldown(resolved.key(), cooldown);
            }
        }
    }
}

pub struct RequestGate {
    directory: Option<PathBuf>,
    interval: Duration,
    state: Mutex<State>,
    enabled: bool,
}

impl RequestGate {
    pub fn new(directory: Option<PathBuf>) -> Self {
        Self {
            directory,
            interval: Duration::from_secs(1),
            state: Mutex::new(State::default()),
            enabled: true,
        }
    }

    #[cfg(test)]
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            ..Self::new(None)
        }
    }

    #[cfg(test)]
    pub fn for_tests(directory: Option<PathBuf>, interval: Duration) -> Self {
        Self {
            interval,
            ..Self::new(directory)
        }
    }

    /// Reuse metadata already fetched by the CLI; never spend requests probing quota scopes.
    pub async fn observe_workspaces(
        &self,
        workspaces: &[NetworkWorkspace],
    ) -> ResultWithDefaultError<()> {
        if !self.enabled {
            return Ok(());
        }
        let (mut state, lock) = self.lock_state().await?;
        state.promote_workspace_cooldowns();
        state.workspace_organizations = workspaces
            .iter()
            .filter_map(|workspace| {
                workspace
                    .organization_id
                    .filter(|id| workspace.id > 0 && *id > 0)
                    .map(|organization| (workspace.id, organization))
            })
            .collect();
        // Also upgrade unresolved cooldowns from older processes/state files.
        state.promote_workspace_cooldowns();
        self.persist(&state, &lock);
        Ok(())
    }

    async fn lock_state(&self) -> ResultWithDefaultError<(MutexGuard<'_, State>, Option<File>)> {
        let mut state = self.state.lock().await;
        let lock = if let Some(directory) = &self.directory {
            match open_lock(directory) {
                Ok(file) => {
                    let deadline = tokio::time::Instant::now() + Duration::from_secs(35);
                    loop {
                        match file.try_lock() {
                            Ok(()) => break,
                            Err(std::fs::TryLockError::WouldBlock)
                                if tokio::time::Instant::now() < deadline =>
                            {
                                tokio::time::sleep(Duration::from_millis(20)).await;
                            }
                            Err(error) => {
                                return Err(Box::new(std::io::Error::other(format!(
                                    "Could not acquire request pacing lock: {error}"
                                ))))
                            }
                        }
                    }
                    if let Ok(bytes) = fs::read(directory.join("state.json")) {
                        if let Ok(stored) = serde_json::from_slice::<State>(&bytes) {
                            *state = stored;
                        }
                    }
                    Some(file)
                }
                Err(_) => None, // Storage failure still permits normal online operation.
            }
        } else {
            None
        };
        state
            .cooldowns
            .retain(|_, cooldown| cooldown.until_ms > now_ms());
        Ok((state, lock))
    }

    pub async fn send(
        &self,
        client: &Client,
        request: RequestBuilder,
    ) -> ResultWithDefaultError<Response> {
        let request = request
            .build()
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send>)?;
        if !self.enabled {
            return send(client, request).await;
        }
        let scope = request_scope(&request);
        // Distinct from metadata locks; keep it through response headers so other
        // processes observe a newly reported limit before sending another request.
        let (mut state, lock) = self.lock_state().await?;
        let now = now_ms();
        if let Some((cooldown, seconds)) = state.cooldown(scope).and_then(|cooldown| {
            cooldown
                .remaining_secs(now)
                .map(|seconds| (cooldown, seconds))
        }) {
            let status =
                StatusCode::from_u16(cooldown.status).unwrap_or(StatusCode::TOO_MANY_REQUESTS);
            return Err(Box::new(HttpError {
                status,
                body: "request not sent: server cooldown is still active".into(),
                remaining: (status == StatusCode::PAYMENT_REQUIRED).then_some(0),
                resets_in: Some(seconds),
                retry_after: Some(seconds),
            }));
        }
        let interval_ms = self.interval.as_millis().min(u64::MAX as u128) as u64;
        // On clock rollback, wait at most one pacing interval, not indefinitely.
        let wait_ms = state
            .last_request_ms
            .saturating_add(interval_ms)
            .saturating_sub(now)
            .min(interval_ms);
        tokio::time::sleep(Duration::from_millis(wait_ms)).await;
        state.last_request_ms = now_ms();
        self.persist(&state, &lock);
        let response = send(client, request).await?;
        let status = response.status();
        if matches!(
            status,
            StatusCode::PAYMENT_REQUIRED | StatusCode::TOO_MANY_REQUESTS
        ) {
            // Some quota responses identify exhaustion only in the body. Classify and
            // persist while still holding the request lock, before another process sends.
            let headers = response.headers().clone();
            let body = response
                .text()
                .await
                .unwrap_or_else(|_| "failed to read error response body".into());
            let error = HttpError::new(status, &headers, &body);
            state.record_response(scope, &error);
            self.persist(&state, &lock);
            return Err(Box::new(error));
        }
        state.record_response(scope, &HttpError::new(status, response.headers(), ""));
        self.persist(&state, &lock);
        Ok(response)
    }

    fn persist(&self, state: &State, lock: &Option<File>) {
        // Never replace a state file without the cross-process lock.
        if lock.is_none() {
            return;
        }
        let Some(directory) = &self.directory else {
            return;
        };
        // Rate-state persistence is best effort, just like metadata persistence.
        let save = || -> std::io::Result<()> {
            let mut temp = tempfile::NamedTempFile::new_in(directory)?;
            serde_json::to_writer(&mut temp, state)?;
            temp.flush()?;
            temp.persist(directory.join("state.json"))
                .map_err(|e| e.error)?;
            Ok(())
        };
        let _ = save();
    }
}

async fn send(client: &Client, request: Request) -> ResultWithDefaultError<Response> {
    client
        .execute(request)
        .await
        .map_err(|_| Box::new(ApiError::Network) as _)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

#[cfg(test)]
mod tests;

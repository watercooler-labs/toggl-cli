//! Shared request pacing and server-directed cooldowns. Never replay a request.
use super::cache::open_lock;
use crate::{error::ApiError, models::ResultWithDefaultError};
use reqwest::{header::HeaderMap, Client, Request, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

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
        self.status == StatusCode::PAYMENT_REQUIRED
            && (self.remaining.is_some_and(|remaining| remaining <= 0)
                || self.body.to_ascii_lowercase().contains("quota"))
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
            write!(f, "\nAPI quota exhausted")?;
            if let Some(seconds) = self.resets_in.or(self.retry_after) {
                write!(f, "; retry in {seconds}s")?;
            }
        } else if self.status == StatusCode::TOO_MANY_REQUESTS {
            write!(
                f,
                "\nRate limited; retry in {}s",
                self.retry_after.unwrap_or(60)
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
}

#[derive(Serialize, Deserialize)]
struct Cooldown {
    until_ms: u64,
    status: u16,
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
        let mut state = self.state.lock().await;
        // A distinct lock avoids inversion with metadata refresh/mutation locks. Hold it
        // through the response headers so another process observes a newly reported limit.
        let _lock = if let Some(directory) = &self.directory {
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
                Err(_) => None, // Unavailable cache storage still permits normal online operation.
            }
        } else {
            None
        };
        let now = now_ms();
        state
            .cooldowns
            .retain(|_, cooldown| cooldown.until_ms > now);
        if let Some(cooldown) = state
            .cooldowns
            .get("*")
            .or_else(|| state.cooldowns.get(&scope))
        {
            let seconds = (cooldown.until_ms - now).div_ceil(1000);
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
        self.persist(&state);
        let response = send(client, request).await?;
        let status = response.status();
        let remaining: Option<i64> = header_number(response.headers(), "x-toggl-quota-remaining");
        let reset: Option<u64> = header_number(response.headers(), "x-toggl-quota-resets-in");
        let cooldown = if status == StatusCode::TOO_MANY_REQUESTS {
            Some((
                "*".into(),
                retry_after(response.headers()).unwrap_or(60),
                429,
            ))
        } else if (status.is_success() || status == StatusCode::PAYMENT_REQUIRED)
            && remaining.is_some_and(|remaining| remaining <= 0)
        {
            reset.map(|seconds| (scope, seconds, 402))
        } else {
            None
        };
        if let Some((scope, seconds, status)) = cooldown {
            state.cooldowns.insert(
                scope,
                Cooldown {
                    until_ms: now_ms().saturating_add(seconds.saturating_mul(1000)),
                    status,
                },
            );
        }
        self.persist(&state);
        Ok(response)
    }

    fn persist(&self, state: &State) {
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

fn request_scope(request: &Request) -> String {
    let parts = request.url().path().split('/').collect::<Vec<_>>();
    for pair in parts.windows(2) {
        if matches!(pair[0], "workspaces" | "workspace") {
            return format!("workspace:{}", pair[1]);
        }
        if pair[0] == "organizations" {
            return format!("organization:{}", pair[1]);
        }
    }
    // Older creation endpoints put the workspace in the JSON body instead of the URL.
    if let Some(workspace) = request
        .body()
        .and_then(|b| b.as_bytes())
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
        .and_then(|body| {
            body.get("workspace_id")
                .or_else(|| body.get("wid"))
                .and_then(|id| id.as_i64())
        })
    {
        return format!("workspace:{workspace}");
    }
    "user".into()
}

#[cfg(test)]
mod tests;

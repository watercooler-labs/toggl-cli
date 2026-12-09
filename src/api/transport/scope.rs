use reqwest::Request;
use std::collections::HashMap;

/// Workspace scopes retain their source ID until metadata identifies the organization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    User,
    Organization(i64),
    Workspace(i64),
    Unknown,
}

impl Scope {
    pub fn key(self) -> String {
        match self {
            Self::User => "user".into(),
            Self::Organization(id) => format!("organization:{id}"),
            Self::Workspace(id) => format!("workspace:{id}"),
            Self::Unknown => "unknown".into(),
        }
    }

    pub fn from_key(key: &str) -> Self {
        if key == "user" {
            return Self::User;
        }
        if let Some(id) = key.strip_prefix("organization:").and_then(positive_id) {
            return Self::Organization(id);
        }
        if let Some(id) = key.strip_prefix("workspace:").and_then(positive_id) {
            return Self::Workspace(id);
        }
        Self::Unknown // Includes the token-wide burst cooldown, "*".
    }

    pub fn resolve(self, organizations: &HashMap<i64, i64>) -> Self {
        match self {
            Self::Workspace(id) => organizations
                .get(&id)
                .copied()
                .map(Self::Organization)
                .unwrap_or(self),
            _ => self,
        }
    }

    pub fn may_share_quota(self, other: Self) -> bool {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => true,
            (Self::User, Self::User) => true,
            (Self::User, _) | (_, Self::User) => false,
            (Self::Organization(a), Self::Organization(b)) => a == b,
            // An unresolved workspace might belong to any known/unknown organization.
            _ => true,
        }
    }
}

fn positive_id(value: &str) -> Option<i64> {
    value.parse::<i64>().ok().filter(|id| *id > 0)
}

pub(super) fn request_scope(request: &Request) -> Scope {
    let path = request.url().path();
    let path = path
        .strip_prefix("/api/v9/")
        .unwrap_or(path.trim_start_matches('/'));
    let parts: Vec<_> = path.trim_end_matches('/').split('/').collect();
    match parts.as_slice() {
        // /me requests use the user bucket, even when their JSON/query mentions a workspace.
        ["me", ..] => Scope::User,
        ["organizations", id, ..] => positive_id(id)
            .map(Scope::Organization)
            .unwrap_or(Scope::Unknown),
        ["workspaces", id, ..] | ["reports", "api", "v3", "workspace", id, ..] => positive_id(id)
            .map(Scope::Workspace)
            .unwrap_or(Scope::Unknown),
        // Legacy time-entry writes put the workspace in the body instead of the URL.
        ["time_entries", ..] => {
            let id = request
                .body()
                .and_then(|body| body.as_bytes())
                .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
                .and_then(|body| {
                    body.get("workspace_id")
                        .or_else(|| body.get("wid"))
                        .and_then(|id| id.as_i64())
                })
                .filter(|id| *id > 0);
            id.map(Scope::Workspace).unwrap_or(Scope::Unknown)
        }
        // Do not misclassify an arbitrary raw endpoint as user-scoped.
        _ => Scope::Unknown,
    }
}

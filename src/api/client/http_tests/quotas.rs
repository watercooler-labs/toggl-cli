use super::*;

const WORKSPACES: &str = r#"[
    {"id":1,"name":"One","admin":true,"organization_id":10},
    {"id":2,"name":"Sibling","admin":true,"organization_id":10},
    {"id":3,"name":"Unrelated","admin":true,"organization_id":20}
]"#;

fn paced(server: &Server, directory: Option<std::path::PathBuf>) -> V9ApiClient {
    let mut client = server.client();
    client.gate = RequestGate::for_tests(directory, Duration::ZERO);
    client
}

#[tokio::test]
async fn raw_and_typed_errors_preserve_quota_headers_without_retries() {
    for raw in [false, true] {
        let mut server = Server::start_with_headers(1, |_| {
            (
                402,
                "quota exceeded",
                "X-Toggl-Quota-Remaining: 0\r\nX-Toggl-Quota-Resets-In: 120\r\n".into(),
            )
        })
        .await;
        let client = paced(&server, None);
        let error = if raw {
            client
                .send_raw("/me/projects", "GET", None)
                .await
                .unwrap_err()
        } else {
            client.get_projects().await.unwrap_err()
        };
        let http = error.downcast_ref::<HttpError>().unwrap();
        assert_eq!(http.status, reqwest::StatusCode::PAYMENT_REQUIRED);
        assert_eq!(http.remaining, Some(0));
        assert_eq!(http.resets_in, Some(120));
        assert!(
            http.to_string()
                .contains("API quota exhausted; retry in 120s")
        );
        assert!(
            client
                .get_projects()
                .await
                .unwrap_err()
                .to_string()
                .contains("request not sent")
        );
        server.finish().await;
    }
}

#[tokio::test]
async fn burst_cooldown_is_shared_across_invocations_and_never_replays_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut server =
        Server::start_with_headers(1, |_| (429, "slow down", "Retry-After: 60\r\n".into())).await;
    let first = paced(&server, Some(dir.path().to_path_buf()));
    let error = first
        .send_raw(
            "/workspaces/1/projects",
            "POST",
            Some(serde_json::json!({"name":"one"})),
        )
        .await
        .unwrap_err();
    assert!(error.to_string().contains("retry in 60s"));
    let second = paced(&server, Some(dir.path().to_path_buf()));
    // Burst cooldowns apply across all endpoints for this token.
    let error = second.get_current_time_entry().await.unwrap_err();
    assert!(error.to_string().contains("request not sent"));
    let requests = server.finish().await;
    assert!(requests[0].starts_with("POST "));
    let state = std::fs::read_to_string(dir.path().join("state.json")).unwrap();
    assert!(!state.contains("one"));
}

#[tokio::test]
async fn subscription_402_does_not_block_unrelated_requests() {
    let mut server = Server::start(2, |request| {
        if request.starts_with("GET /me/tasks ") {
            (402, "upgrade required")
        } else {
            (200, "[]")
        }
    })
    .await;
    let client = paced(&server, None);
    assert!(client.get_tasks().await.is_err());
    client.get_projects().await.unwrap();
    server.finish().await;
}

#[tokio::test]
async fn exhausted_workspace_quota_blocks_sibling_workspaces_not_other_organizations() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start_with_headers(4, |request| {
        if request.starts_with("GET /me/workspaces ") {
            return (200, WORKSPACES, String::new());
        }
        if request.starts_with("GET /workspaces/1/tags ") {
            (
                402,
                "quota exhausted",
                "X-Toggl-Quota-Remaining: 0\r\nX-Toggl-Quota-Resets-In: 120\r\n".into(),
            )
        } else {
            (200, "[]", String::new())
        }
    })
    .await;
    let client = paced(&server, Some(dir.path().into()));
    client.get_workspaces().await.unwrap();
    assert!(client.get_tags(1).await.is_err());
    assert!(
        client
            .get_tags(1)
            .await
            .unwrap_err()
            .to_string()
            .contains("request not sent")
    );
    // New clients load the same organization map and cooldown without API probes.
    let next = paced(&server, Some(dir.path().into()));
    for path in [
        "/workspaces/2/tags",
        "/organizations/10",
        "/reports/api/v3/workspace/2/search/time_entries",
    ] {
        assert!(
            next.send_raw(path, "GET", None)
                .await
                .unwrap_err()
                .to_string()
                .contains("request not sent")
        );
    }
    assert!(
        next.create_network_time_entry(NetworkTimeEntry {
            workspace_id: 2,
            ..crate::models::TimeEntry::default().into()
        })
        .await
        .unwrap_err()
        .to_string()
        .contains("request not sent")
    );
    next.get_projects().await.unwrap();
    next.get_tags(3).await.unwrap();
    server.finish().await;
}

#[tokio::test]
async fn organization_and_reports_limits_also_block_sibling_workspace_writes() {
    for (path, method) in [
        ("/organizations/10", "GET"),
        ("/reports/api/v3/workspace/2/search/time_entries", "POST"),
    ] {
        let mut server = Server::start_with_headers(3, move |request| {
            if request.starts_with("GET /me/workspaces ") {
                (200, WORKSPACES, String::new())
            } else if request.split_whitespace().nth(1) == Some(path) {
                (
                    402,
                    "quota exhausted",
                    "X-Toggl-Quota-Remaining: 0\r\nX-Toggl-Quota-Resets-In: 120\r\n".into(),
                )
            } else {
                (200, "[]", String::new())
            }
        })
        .await;
        let client = paced(&server, None);
        client.get_workspaces().await.unwrap();
        assert!(client.send_raw(path, method, None).await.is_err());
        assert!(
            client
                .delete_project(1, 42)
                .await
                .unwrap_err()
                .to_string()
                .contains("request not sent")
        );
        assert!(
            client
                .get_tags(2)
                .await
                .unwrap_err()
                .to_string()
                .contains("request not sent")
        );
        client.get_tags(3).await.unwrap();
        server.finish().await;
    }
}

#[tokio::test]
async fn unresolved_workspace_cooldowns_allow_metadata_reads_to_identify_the_organization() {
    let mut server = Server::start_with_headers(4, |request| {
        if request.starts_with("GET /workspaces/1/tags ") {
            (
                402,
                "quota exhausted",
                "X-Toggl-Quota-Remaining: 0\r\nX-Toggl-Quota-Resets-In: 120\r\n".into(),
            )
        } else if request.starts_with("GET /me/workspaces ") {
            (200, WORKSPACES, String::new())
        } else {
            (200, "[]", String::new())
        }
    })
    .await;
    let client = paced(&server, None);
    assert!(client.get_tags(1).await.is_err());
    for path in ["/workspaces/2/tags", "/organizations/20", "/unrecognized"] {
        assert!(
            client
                .send_raw(path, "GET", None)
                .await
                .unwrap_err()
                .to_string()
                .contains("request not sent")
        );
    }
    client.get_projects().await.unwrap(); // User bucket is independent.
    client.get_workspaces().await.unwrap();
    assert!(
        client
            .get_tags(2)
            .await
            .unwrap_err()
            .to_string()
            .contains("request not sent")
    );
    client.get_tags(3).await.unwrap(); // Proven to belong to a different organization.
    server.finish().await;
}

#[tokio::test]
async fn cold_warm_and_uncached_bootstraps_teach_organization_scopes() {
    use crate::api::cache::{CacheMode, CacheOptions};
    for (mode, prewarm) in [
        (CacheMode::Normal, false),
        (CacheMode::Normal, true),
        (CacheMode::Disabled, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut server = Server::start_with_headers(3, |request| {
            if request.starts_with("GET /me?with_related_data=true ") {
                (
                    200,
                    format!(r#"{{"default_workspace_id":1,"workspaces":{WORKSPACES}}}"#),
                    String::new(),
                )
            } else if request.starts_with("GET /workspaces/1/tags ") {
                (
                    402,
                    "quota exhausted".into(),
                    "X-Toggl-Quota-Remaining: 0\r\nX-Toggl-Quota-Resets-In: 120\r\n".into(),
                )
            } else {
                (200, "[]".into(), String::new())
            }
        })
        .await;
        let cache = || {
            MetadataCache::at(
                Some(dir.path().join("metadata")),
                &server.url,
                "test-token",
                CacheOptions {
                    mode,
                    ..Default::default()
                },
            )
        };
        if prewarm {
            let mut seed = server.client();
            seed.cache = cache();
            seed.get_timer_context().await.unwrap(); // Disabled gate: no organization map yet.
        }
        let mut client = paced(&server, Some(dir.path().join("requests")));
        client.cache = cache();
        client.get_timer_context().await.unwrap();
        assert!(client.get_tags(1).await.is_err());
        client.clear_cache().await.unwrap(); // Clearing display metadata must not bypass quota.
        let next = paced(&server, Some(dir.path().join("requests")));
        assert!(
            next.get_tags(2)
                .await
                .unwrap_err()
                .to_string()
                .contains("request not sent")
        );
        next.get_tags(3).await.unwrap();
        let state = std::fs::read_to_string(dir.path().join("requests/state.json")).unwrap();
        assert!(!state.contains("Sibling")); // Only IDs, not workspace/profile payloads.
        server.finish().await;
    }
}

#[tokio::test]
async fn successful_last_request_prevents_extra_calls_until_reset() {
    let mut server = Server::start_with_headers(1, |_| {
        (
            200,
            "[]",
            "X-Toggl-Quota-Remaining: 0\r\nX-Toggl-Quota-Resets-In: 120\r\n".into(),
        )
    })
    .await;
    let client = paced(&server, None);
    client.get_projects().await.unwrap();
    assert!(
        client
            .get_clients()
            .await
            .unwrap_err()
            .to_string()
            .contains("request not sent")
    );
    server.finish().await;
}

#[tokio::test]
async fn expired_cooldowns_allow_requests_again() {
    let mut server =
        Server::start_with_headers(2, |_| (429, "limited", "Retry-After: 0\r\n".into())).await;
    let client = paced(&server, None);
    for _ in 0..2 {
        let error = client.get_projects().await.unwrap_err();
        assert!(!error.to_string().contains("request not sent"));
    }
    server.finish().await;
}

#[tokio::test]
async fn quota_body_and_partial_headers_persist_cooldowns_without_retries() {
    for (headers, delay) in [
        ("X-Toggl-Quota-Resets-In: 120\r\n", 120),
        ("Retry-After: 90\r\n", 90),
        ("X-Toggl-Quota-Resets-In: 10\r\nRetry-After: 90\r\n", 90),
        ("X-Toggl-Quota-Resets-In: 120\r\nRetry-After: 10\r\n", 120),
        ("X-Toggl-Quota-Remaining: 0\r\n", 3600),
        (
            "X-Toggl-Quota-Resets-In: invalid\r\nRetry-After: -1\r\n",
            3600,
        ),
        ("", 3600),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut server =
            Server::start_with_headers(1, move |_| (402, "API quota exceeded", headers.into()))
                .await;
        let client = paced(&server, Some(dir.path().into()));
        let error = client
            .send_raw(
                "/workspaces/1/projects",
                "POST",
                Some(serde_json::json!({"name":"never replay"})),
            )
            .await
            .unwrap_err();
        assert!(
            error.to_string().contains(&format!("retry in {delay}s")),
            "{error}"
        );
        let next = paced(&server, Some(dir.path().into()));
        assert!(
            next.get_tags(1)
                .await
                .unwrap_err()
                .to_string()
                .contains("request not sent")
        );
        assert!(server.finish().await[0].starts_with("POST "));
    }
}

#[tokio::test]
async fn headerless_burst_limits_back_off_for_three_minutes() {
    for headers in ["", "Retry-After: invalid\r\n"] {
        let dir = tempfile::tempdir().unwrap();
        let mut server =
            Server::start_with_headers(1, move |_| (429, "limited", headers.into())).await;
        let client = paced(&server, Some(dir.path().into()));
        assert!(
            client
                .get_projects()
                .await
                .unwrap_err()
                .to_string()
                .contains("retry in 180s")
        );
        let next = paced(&server, Some(dir.path().into()));
        assert!(
            next.get_tags(1)
                .await
                .unwrap_err()
                .to_string()
                .contains("request not sent")
        );
        server.finish().await;
    }
}

#[tokio::test]
async fn simultaneous_burst_and_quota_limits_keep_both_scopes() {
    let mut server = Server::start_with_headers(2, |request| {
        if request.starts_with("GET /me/projects ") {
            (
                429,
                "limited",
                "Retry-After: 0\r\nX-Toggl-Quota-Remaining: 0\r\nX-Toggl-Quota-Resets-In: 120\r\n"
                    .into(),
            )
        } else {
            (200, "[]", String::new())
        }
    })
    .await;
    let client = paced(&server, None);
    assert!(
        client
            .get_projects()
            .await
            .unwrap_err()
            .to_string()
            .contains("retry in 120s")
    );
    assert!(
        client
            .get_clients()
            .await
            .unwrap_err()
            .to_string()
            .contains("request not sent")
    );
    client.get_tags(1).await.unwrap(); // Burst cooldown expired, and this isn't the user quota.
    server.finish().await;
}

#[tokio::test]
async fn successful_last_request_without_reset_metadata_uses_conservative_fallback() {
    let mut server =
        Server::start_with_headers(1, |_| (200, "[]", "X-Toggl-Quota-Remaining: 0\r\n".into()))
            .await;
    let client = paced(&server, None);
    client.get_projects().await.unwrap();
    let error = client.get_clients().await.unwrap_err().to_string();
    assert!(
        error.contains("request not sent") && error.contains("retry in 3600s"),
        "{error}"
    );
    server.finish().await;
}

#[tokio::test]
async fn pacing_serializes_concurrent_requests_across_clients() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(3, |_| (200, "[]")).await;
    let mut first = server.client();
    first.gate = RequestGate::for_tests(Some(dir.path().into()), Duration::from_millis(40));
    let mut second = server.client();
    second.gate = RequestGate::for_tests(Some(dir.path().into()), Duration::from_millis(40));
    let start = tokio::time::Instant::now();
    let (a, b, c) = tokio::join!(
        first.get_projects(),
        second.get_tasks(),
        first.get_clients()
    );
    a.unwrap();
    b.unwrap();
    c.unwrap();
    assert!(start.elapsed() >= Duration::from_millis(78));
    server.finish().await;
}

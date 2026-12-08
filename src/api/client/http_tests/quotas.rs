use super::*;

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
        assert!(http
            .to_string()
            .contains("API quota exhausted; retry in 120s"));
        assert!(client
            .get_projects()
            .await
            .unwrap_err()
            .to_string()
            .contains("request not sent"));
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
async fn exhausted_workspace_quota_does_not_block_user_or_other_workspace_reads() {
    let mut server = Server::start_with_headers(3, |request| {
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
    let client = paced(&server, None);
    assert!(client.get_tags(1).await.is_err());
    assert!(client
        .get_tags(1)
        .await
        .unwrap_err()
        .to_string()
        .contains("request not sent"));
    client.get_projects().await.unwrap();
    client.get_tags(2).await.unwrap();
    server.finish().await;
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
    assert!(client
        .get_clients()
        .await
        .unwrap_err()
        .to_string()
        .contains("request not sent"));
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

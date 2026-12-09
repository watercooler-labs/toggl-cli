use super::*;

#[test]
fn quota_errors_are_distinct_from_subscription_errors() {
    let headers = HeaderMap::new();
    let subscription = HttpError::new(
        StatusCode::PAYMENT_REQUIRED,
        &headers,
        "Upgrade to access this feature",
    );
    assert!(!subscription.quota_exhausted());
    assert!(!subscription.to_string().contains("retry in"));
    let subscription = HttpError::new(
        StatusCode::PAYMENT_REQUIRED,
        &headers,
        "Upgrade to unlock this quota feature",
    );
    assert!(!subscription.quota_exhausted());
    let mut headers = HeaderMap::new();
    headers.insert("x-toggl-quota-remaining", "0".parse().unwrap());
    headers.insert("x-toggl-quota-resets-in", "120".parse().unwrap());
    let quota = HttpError::new(StatusCode::PAYMENT_REQUIRED, &headers, "quota exceeded");
    assert!(quota.quota_exhausted());
    assert!(quota.to_string().contains("retry in 120s"));
}

#[test]
fn body_identified_quota_errors_use_reset_or_retry_after_and_safe_fallbacks() {
    let mut headers = HeaderMap::new();
    let quota = HttpError::new(StatusCode::PAYMENT_REQUIRED, &headers, "Quota exhausted");
    assert_eq!(quota.retry_delay(), Some(3600));
    headers.insert("retry-after", "90".parse().unwrap());
    headers.insert("x-toggl-quota-resets-in", "120".parse().unwrap());
    let quota = HttpError::new(StatusCode::PAYMENT_REQUIRED, &headers, "Quota exhausted");
    assert_eq!(quota.retry_delay(), Some(120));
    // Merely having a reset header does not turn a subscription failure into exhaustion.
    headers.insert("x-toggl-quota-remaining", "10".parse().unwrap());
    let subscription = HttpError::new(
        StatusCode::PAYMENT_REQUIRED,
        &headers,
        "Upgrade to use this feature",
    );
    assert_eq!(subscription.retry_delay(), None);
    assert!(!subscription.to_string().contains("retry in"));
}

#[test]
fn retry_after_supports_seconds_and_http_dates() {
    let mut headers = HeaderMap::new();
    headers.insert("retry-after", "42".parse().unwrap());
    assert_eq!(retry_after(&headers), Some(42));
    let date = httpdate::fmt_http_date(SystemTime::now() + Duration::from_secs(60));
    headers.insert("retry-after", date.parse().unwrap());
    assert!((58..=60).contains(&retry_after(&headers).unwrap()));
    headers.insert(
        "retry-after",
        "Wed, 21 Oct 2015 07:28:00 GMT".parse().unwrap(),
    );
    assert_eq!(retry_after(&headers), Some(0));
    for value in ["invalid", "-1"] {
        headers.insert("retry-after", value.parse().unwrap());
        assert_eq!(retry_after(&headers), None);
    }
}

#[test]
fn scope_distinguishes_user_data_from_workspace_requests() {
    let client = Client::new();
    for (path, expected) in [
        ("/api/v9/me?with_related_data=true", "user"),
        ("/api/v9/me/projects", "user"),
        ("/api/v9/workspaces/42/tags", "workspace:42"),
        (
            "/reports/api/v3/workspace/42/search/time_entries",
            "workspace:42",
        ),
        ("/api/v9/organizations/23", "organization:23"),
        ("/api/v9/organizations/23/workspaces/42", "organization:23"),
        ("/api/v9/workspaces/0/tags", "unknown"),
        ("/api/v9/workspaces/not-an-id/tags", "unknown"),
        ("/api/v9/unrecognized", "unknown"),
        ("/api/v10/workspaces/42", "unknown"),
    ] {
        let request = client
            .get(format!("https://example.test{path}"))
            .build()
            .unwrap();
        assert_eq!(request_scope(&request).key(), expected);
    }
    let request = client
        .post("https://example.test/api/v9/time_entries")
        .json(&serde_json::json!({"workspace_id":42}))
        .build()
        .unwrap();
    assert_eq!(request_scope(&request), Scope::Workspace(42));
    let request = client
        .post("https://example.test/api/v9/me")
        .json(&serde_json::json!({"workspace_id":42}))
        .build()
        .unwrap();
    assert_eq!(request_scope(&request), Scope::User);
}

#[test]
fn workspace_buckets_resolve_to_shared_organizations() {
    let mut state = State::default();
    state
        .workspace_organizations
        .extend([(1, 10), (2, 10), (3, 20)]);
    // Simulates a cooldown written by the older workspace-scoped implementation.
    state.cooldowns.insert(
        "workspace:1".into(),
        Cooldown {
            until_ms: 100,
            status: 402,
        },
    );
    assert!(state.cooldown(Scope::Workspace(2)).is_some());
    assert!(state.cooldown(Scope::Organization(10)).is_some());
    assert!(state.cooldown(Scope::Workspace(3)).is_none());
    assert!(state.cooldown(Scope::User).is_none());
    assert!(state.cooldown(Scope::Workspace(99)).is_some());
    assert!(state.cooldown(Scope::Unknown).is_some());
    state.promote_workspace_cooldowns();
    assert!(!state.cooldowns.contains_key("workspace:1"));
    assert_eq!(state.cooldowns["organization:10"].until_ms, 100);
}

#[test]
fn unresolved_workspaces_hold_organization_requests_not_user_reads() {
    let mut state = State::default();
    state.cooldowns.insert(
        "workspace:1".into(),
        Cooldown {
            until_ms: 100,
            status: 402,
        },
    );
    for scope in [
        Scope::Workspace(1),
        Scope::Workspace(2),
        Scope::Organization(20),
    ] {
        assert!(state.cooldown(scope).is_some());
    }
    assert!(state.cooldown(Scope::User).is_none());
    state.workspace_organizations.insert(1, 10);
    state.promote_workspace_cooldowns();
    assert!(state.cooldown(Scope::Organization(20)).is_none());
}

#[test]
fn overlapping_cooldowns_keep_the_longest_delay() {
    let mut state = State::default();
    state.workspace_organizations.insert(1, 10);
    state.insert_cooldown(
        "*".into(),
        Cooldown {
            until_ms: 100,
            status: 429,
        },
    );
    state.insert_cooldown(
        "organization:10".into(),
        Cooldown {
            until_ms: 200,
            status: 402,
        },
    );
    state.insert_cooldown(
        "organization:10".into(),
        Cooldown {
            until_ms: 150,
            status: 402,
        },
    );
    state.insert_cooldown(
        "workspace:1".into(),
        Cooldown {
            until_ms: 300,
            status: 402,
        },
    );
    state.promote_workspace_cooldowns();
    assert_eq!(state.cooldown(Scope::Workspace(1)).unwrap().until_ms, 300);
    assert_eq!(state.cooldown(Scope::User).unwrap().until_ms, 100);
}

#[test]
fn cooldown_checks_handle_expiry_boundaries_without_underflow() {
    let cooldown = Cooldown {
        until_ms: 10_000,
        status: 402,
    };
    assert_eq!(cooldown.remaining_secs(8_999), Some(2));
    assert_eq!(cooldown.remaining_secs(9_999), Some(1));
    assert_eq!(cooldown.remaining_secs(10_000), None);
    assert_eq!(cooldown.remaining_secs(10_001), None);
}

#[test]
fn old_request_state_without_organization_map_is_readable() {
    let state: State = serde_json::from_str(
        r#"{"last_request_ms":0,"cooldowns":{"workspace:1":{"until_ms":100,"status":402}}}"#,
    )
    .unwrap();
    assert!(state.workspace_organizations.is_empty());
    assert!(state.cooldown(Scope::Workspace(2)).is_some());
}

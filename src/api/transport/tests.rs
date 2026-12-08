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
    let mut headers = HeaderMap::new();
    headers.insert("x-toggl-quota-remaining", "0".parse().unwrap());
    headers.insert("x-toggl-quota-resets-in", "120".parse().unwrap());
    let quota = HttpError::new(StatusCode::PAYMENT_REQUIRED, &headers, "quota exceeded");
    assert!(quota.quota_exhausted());
    assert!(quota.to_string().contains("retry in 120s"));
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
    ] {
        let request = client
            .get(format!("https://example.test{path}"))
            .build()
            .unwrap();
        assert_eq!(request_scope(&request), expected);
    }
    let request = client
        .post("https://example.test/api/v9/time_entries")
        .json(&serde_json::json!({"workspace_id":42}))
        .build()
        .unwrap();
    assert_eq!(request_scope(&request), "workspace:42");
}

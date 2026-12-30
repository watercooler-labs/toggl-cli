use super::*;
use crate::api::cache::{CacheMode, CacheOptions};
use crate::arguments::EntryArgs;
use serde_json::json;
use std::path::Path;

fn project(id: i64) -> Value {
    json!({"id":id,"name":"Project","workspace_id":1,"client_id":null,
        "is_private":false,"active":true,"at":"2026-01-01T00:00:00Z",
        "created_at":"2026-01-01T00:00:00Z","color":"#123456"})
}

fn bootstrap() -> Value {
    json!({"default_workspace_id":1,"email":"test@example.com", "api_token":"DO-NOT-PERSIST",
        "projects":[project(10)], "tasks":[], "clients":[], "workspaces":[{"id":1,"name":"Workspace","admin":true,"organization_id":1}],
        "time_entries":[{"description":"PRIVATE-HISTORY"}], "extra_secret":"SECRET-EXTRA"})
}

fn cached_client(server: &Server, root: &Path, options: CacheOptions) -> V9ApiClient {
    let mut client = server.client();
    client.cache = MetadataCache::at(Some(root.into()), &server.url, "TOKEN-SECRET", options);
    client
}

fn disk_text(path: &Path) -> String {
    std::fs::read_dir(path)
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            if path.is_dir() {
                disk_text(&path)
            } else {
                std::fs::read_to_string(path).unwrap()
            }
        })
        .collect()
}

#[tokio::test]
async fn bootstrap_seeds_normalized_metadata_but_never_credentials_or_history() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(6, |request| {
        if request.starts_with("GET /me?with_related_data=true ") { (200, bootstrap().to_string()) }
        else if request.starts_with("GET /me ") {
            (200, json!({"api_token":"DO-NOT-PERSIST", "email":"test@example.com", "timezone":"UTC", "default_workspace_id":1}).to_string())
        } else if request.starts_with("GET /me/time_entries/current ") { (200, "null".into()) }
        else { (200, "[]".into()) }
    }).await;
    let first = cached_client(&server, dir.path(), CacheOptions::default());
    assert_eq!(first.get_timer_context().await.unwrap().projects.len(), 1);
    first.get_tags(1).await.unwrap();
    let second = cached_client(&server, dir.path(), CacheOptions::default());
    assert_eq!(second.get_projects().await.unwrap().len(), 1);
    assert!(second.get_tasks().await.unwrap().is_empty());
    second.get_clients().await.unwrap();
    second.get_workspaces().await.unwrap();
    second.get_tags(1).await.unwrap();
    assert_eq!(
        second.get_user_profile().await.unwrap().email,
        "test@example.com"
    );
    second.get_timer_context().await.unwrap();
    for _ in 0..2 {
        second.get_current_time_entry().await.unwrap();
    }
    second.get_user().await.unwrap(); // Auth is always live.
    second.send_raw("/me/projects", "GET", None).await.unwrap(); // Raw GET is always live.
    let text = disk_text(dir.path());
    for secret in [
        "DO-NOT-PERSIST",
        "TOKEN-SECRET",
        "PRIVATE-HISTORY",
        "SECRET-EXTRA",
        "api_token",
        "time_entries",
    ] {
        assert!(!text.contains(secret), "cached {secret}");
    }
    server.finish().await;
}

#[tokio::test]
async fn profile_cache_deserializes_only_whitelisted_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(1, |_| (200, bootstrap().to_string())).await;
    for _ in 0..2 {
        cached_client(&server, dir.path(), CacheOptions::default())
            .get_user_profile()
            .await
            .unwrap();
    }
    let text = disk_text(dir.path());
    assert!(text.contains("test@example.com"));
    assert!(!text.contains("api_token"));
    assert!(!text.contains("projects"));
    server.finish().await;
}

#[tokio::test]
async fn refresh_and_disabled_modes_have_explicit_request_budgets() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(4, |_| (200, "[]")).await;
    let normal = cached_client(&server, dir.path(), CacheOptions::default());
    normal.get_projects().await.unwrap();
    let refresh = cached_client(
        &server,
        dir.path(),
        CacheOptions {
            mode: CacheMode::Refresh,
            ..Default::default()
        },
    );
    refresh.get_projects().await.unwrap();
    refresh.get_projects().await.unwrap();
    let disabled = cached_client(
        &server,
        dir.path(),
        CacheOptions {
            mode: CacheMode::Disabled,
            ..Default::default()
        },
    );
    disabled.get_projects().await.unwrap();
    disabled.get_projects().await.unwrap();
    normal.get_projects().await.unwrap();
    server.finish().await;
}

#[tokio::test]
async fn independent_clients_coalesce_refreshes_and_observe_clears() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(2, |_| (200, "[]")).await;
    let first = cached_client(&server, dir.path(), CacheOptions::default());
    let second = cached_client(&server, dir.path(), CacheOptions::default());
    let (a, b) = tokio::join!(first.get_projects(), second.get_projects());
    a.unwrap();
    b.unwrap();
    first.clear_cache().await.unwrap();
    second.get_projects().await.unwrap();
    server.finish().await;
}

#[tokio::test]
async fn project_mutations_invalidate_projects_and_tasks_but_keep_clients() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(6, |request| {
        if request.starts_with("PUT ") {
            (200, project(10).to_string())
        } else {
            (200, "[]".into())
        }
    })
    .await;
    let first = cached_client(&server, dir.path(), CacheOptions::default());
    first.get_projects().await.unwrap();
    first.get_tasks().await.unwrap();
    first.get_clients().await.unwrap();
    let second = cached_client(
        &server,
        dir.path(),
        CacheOptions {
            mode: CacheMode::Disabled,
            ..Default::default()
        },
    );
    second.rename_project(1, 10, "New".into()).await.unwrap();
    first.get_projects().await.unwrap();
    first.get_tasks().await.unwrap();
    first.get_clients().await.unwrap();
    server.finish().await;
}

#[tokio::test]
async fn failed_mutations_also_invalidate_uncertain_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(3, |request| {
        if request.starts_with("DELETE ") {
            (500, "uncertain")
        } else {
            (200, "[]")
        }
    })
    .await;
    let client = cached_client(&server, dir.path(), CacheOptions::default());
    client.get_projects().await.unwrap();
    assert!(client.delete_project(1, 10).await.is_err());
    client.get_projects().await.unwrap();
    server.finish().await;
}

#[tokio::test]
async fn raw_writes_invalidate_cached_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(3, |_| (200, "[]")).await;
    let client = cached_client(&server, dir.path(), CacheOptions::default());
    client.get_projects().await.unwrap();
    client
        .send_raw(
            "/workspaces/1/projects/10",
            "PUT",
            Some(json!({"name":"new"})),
        )
        .await
        .unwrap();
    client.get_projects().await.unwrap();
    server.finish().await;
}

#[tokio::test]
async fn destructive_name_lookup_does_not_trust_cached_matches() {
    use crate::commands::rename_project::RenameProjectCommand;
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(2, |request| {
        if request.starts_with("GET /me/projects ") {
            (200, json!([project(20)]).to_string())
        } else if request.starts_with("PUT /workspaces/1/projects/20 ") {
            (200, project(20).to_string())
        } else {
            (500, "wrong cached target".into())
        }
    })
    .await;
    let client = cached_client(&server, dir.path(), CacheOptions::default());
    {
        let mut cache = client.cache.lock().await;
        cache.put("projects", &vec![project(10)]);
        cache.persist();
    }
    RenameProjectCommand::execute(client, "Project".into(), "renamed".into())
        .await
        .unwrap();
    server.finish().await;
}

#[tokio::test]
async fn errors_and_invalid_json_are_not_cached() {
    for (status, body) in [(403, "denied"), (429, "limited"), (200, "broken")] {
        let dir = tempfile::tempdir().unwrap();
        let mut server = Server::start(2, move |_| (status, body)).await;
        let client = cached_client(&server, dir.path(), CacheOptions::default());
        assert!(client.get_projects().await.is_err());
        assert!(client.get_projects().await.is_err());
        server.finish().await;
    }
}

#[tokio::test]
async fn start_refreshes_missing_names_once_then_runs_without_metadata_requests() {
    use crate::{commands::start::StartCommand, models::TimeEntry, test_support::CancelPicker};
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let bootstraps = AtomicUsize::new(0);
    let mut server = Server::start(6, move |request| {
        if request.starts_with("GET /me?") {
            let mut data = bootstrap();
            if bootstraps.fetch_add(1, Ordering::Relaxed) == 0 {
                data["projects"] = json!([]);
            }
            (200, data.to_string())
        } else if request.starts_with("GET /me/time_entries/current ") {
            (200, "null".into())
        } else if request.starts_with("POST /time_entries ") {
            let mut body: Value =
                serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
            body["id"] = json!(42);
            (200, body.to_string())
        } else {
            (500, "unexpected".into())
        }
    })
    .await;
    cached_client(&server, dir.path(), CacheOptions::default())
        .get_timer_context()
        .await
        .unwrap();
    for _ in 0..2 {
        StartCommand::execute_with_config(
            cached_client(&server, dir.path(), CacheOptions::default()),
            Box::new(CancelPicker),
            EntryArgs {
                description: Some("work".into()),
                project: Some("Project".into()),
                ..Default::default()
            },
            false,
            |_| Ok(TimeEntry::default()),
        )
        .await
        .unwrap();
    }
    let requests = server.finish().await;
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.starts_with("GET /me?"))
            .count(),
        2
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.starts_with("GET /me/time_entries/current "))
            .count(),
        2
    );
}

#[tokio::test]
async fn genuine_cached_name_miss_refreshes_once_without_writing() {
    use crate::{commands::start::StartCommand, models::TimeEntry, test_support::CancelPicker};
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(2, |_| (200, bootstrap().to_string())).await;
    cached_client(&server, dir.path(), CacheOptions::default())
        .get_timer_context()
        .await
        .unwrap();
    let result = StartCommand::execute_with_config(
        cached_client(&server, dir.path(), CacheOptions::default()),
        Box::new(CancelPicker),
        EntryArgs {
            project: Some("missing".into()),
            ..Default::default()
        },
        false,
        |_| Ok(TimeEntry::default()),
    )
    .await;
    assert!(result.unwrap_err().to_string().contains("not found"));
    server.finish().await;
}

#[tokio::test]
async fn implicit_edits_preserve_ids_missing_from_cached_metadata() {
    use crate::commands::edit::EditCommand;
    let dir = tempfile::tempdir().unwrap();
    let raw = json!({"id":42,"description":"old", "workspace_id":1,"user_id":200,
        "start":"2026-01-01T00:00:00Z","stop":null,"duration":-1,"billable":false,
        "project_id":999,"task_id":998,"tags":[]});
    let mut server = Server::start(4, move |request| {
        if request.starts_with("GET /me?") {
            (200, bootstrap().to_string())
        } else if request.starts_with("GET /me/time_entries ") {
            (200, json!([raw]).to_string())
        } else {
            (200, raw.to_string())
        }
    })
    .await;
    cached_client(&server, dir.path(), CacheOptions::default())
        .get_timer_context()
        .await
        .unwrap();
    EditCommand::execute(
        cached_client(&server, dir.path(), CacheOptions::default()),
        None,
        Some("changed".into()),
        None,
        None,
        None,
        None,
    )
    .await
    .unwrap();
    let requests = server.finish().await;
    let write = requests.iter().find(|r| r.starts_with("PUT ")).unwrap();
    let body: Value = serde_json::from_str(write.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["project_id"], 999);
    assert_eq!(body["task_id"], 998);
    assert_eq!(body["user_id"], 200);
    assert_eq!(body["description"], "changed");
}

#[tokio::test]
async fn tags_are_workspace_scoped_and_tag_writes_invalidate_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(4, |request| {
        if request.starts_with("POST ") {
            (200, r#"{"id":9,"name":"new","workspace_id":1}"#)
        } else {
            (200, "[]")
        }
    })
    .await;
    let client = cached_client(&server, dir.path(), CacheOptions::default());
    client.get_tags(1).await.unwrap();
    client.get_tags(2).await.unwrap();
    client.get_tags(1).await.unwrap();
    client.get_tags(2).await.unwrap();
    client.create_tag(1, "new".into()).await.unwrap();
    client.get_tags(1).await.unwrap();
    server.finish().await;
}

#[tokio::test]
async fn related_data_without_workspaces_is_an_error_and_is_never_cached() {
    for workspaces in [Value::Null, json!([])] {
        for mode in [CacheMode::Normal, CacheMode::Disabled] {
            let dir = tempfile::tempdir().unwrap();
            let workspaces = workspaces.clone();
            let mut server = Server::start(3, move |request| {
                if request.starts_with("GET /me/projects ") {
                    return (200, json!([project(10)]).to_string());
                }
                let mut body = bootstrap();
                body["projects"] = Value::Null;
                body["workspaces"] = workspaces.clone();
                (200, body.to_string())
            })
            .await;
            let options = CacheOptions {
                mode,
                ..Default::default()
            };
            let client = cached_client(&server, dir.path(), options);
            for _ in 0..2 {
                let Err(error) = client.get_timer_context().await else {
                    panic!("missing related data must fail");
                };
                assert!(error.to_string().contains("with_related_data"), "{error}");
            }
            assert_eq!(client.get_projects().await.unwrap().len(), 1);
            server.finish().await;
        }
    }
}

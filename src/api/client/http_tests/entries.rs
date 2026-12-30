use super::*;
use crate::commands::{delete::DeleteCommand, edit::EditCommand};
use crate::parcel::Parcel;
use serde_json::json;

fn entry(project: Option<i64>, task: Option<i64>) -> Value {
    json!({
        "id": 42, "description": "old entry", "workspace_id": 73, "user_id": 200,
        "start": "2010-01-02T03:00:00Z", "stop": "2010-01-02T04:00:00Z",
        "duration": 3600, "billable": true, "tags": ["original"],
        "project_id": project, "task_id": task, "created_with": "original-client"
    })
}

fn projects() -> Value {
    json!([
        project(10, 73, "Original"),
        project(20, 73, "Replacement"),
        project(30, 99, "Replacement")
    ])
}

fn project(id: i64, workspace: i64, name: &str) -> Value {
    json!({"id": id, "name": name, "workspace_id": workspace,
        "client_id": 91, "is_private": true, "active": true,
        "at": "2026-01-01T00:00:00Z", "created_at": "2009-01-01T00:00:00Z",
        "color": "#123456", "billable": true})
}

fn tasks() -> Value {
    json!([
        {"id": 11, "name": "Task", "workspace_id": 73, "project_id": 10},
        {"id": 21, "name": "Task", "workspace_id": 73, "project_id": 20},
        {"id": 22, "name": "Other", "workspace_id": 73, "project_id": 20},
        {"id": 31, "name": "Task", "workspace_id": 99, "project_id": 30}
    ])
}

async fn server(count: usize, raw: Value, project_data: Value, task_data: Value) -> Server {
    Server::start(count, move |request| {
        let route = request.lines().next().unwrap();
        match route {
            "GET /me/time_entries/42 HTTP/1.1" => (200, raw.to_string()),
            "GET /me/projects HTTP/1.1" => (200, project_data.to_string()),
            "GET /me/tasks HTTP/1.1" => (200, task_data.to_string()),
            "PUT /workspaces/73/time_entries/42 HTTP/1.1" => (200, raw.to_string()),
            "DELETE /workspaces/73/time_entries/42 HTTP/1.1" => (204, String::new()),
            _ => (500, format!("Unexpected request: {route}")),
        }
    })
    .await
}

async fn finish(server: &mut Server, expected: &[&str]) -> Vec<String> {
    let requests = server.finish().await;
    let routes: Vec<_> = requests.iter().map(|r| r.lines().next().unwrap()).collect();
    let expected: Vec<_> = expected.iter().map(|r| format!("{r} HTTP/1.1")).collect();
    assert_eq!(routes, expected);
    requests
}

fn written(requests: &[String]) -> Value {
    let request = requests.iter().find(|r| r.starts_with("PUT ")).unwrap();
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

#[derive(Default)]
struct Flags {
    description: Option<String>,
    project: Option<String>,
    tags: Option<Vec<String>>,
    start: Option<String>,
    stop: Option<String>,
}

async fn edit(client: V9ApiClient, flags: Flags) -> ResultWithDefaultError<()> {
    EditCommand::execute_with_editor(
        client,
        Some(42),
        flags.description,
        flags.project,
        flags.tags,
        flags.start,
        flags.stop,
        |_| panic!("flag edits must not open the editor"),
    )
    .await
}

fn description() -> Flags {
    Flags {
        description: Some("updated".into()),
        ..Default::default()
    }
}

async fn editor(
    client: V9ApiClient,
    transform: impl FnOnce(String) -> String,
) -> ResultWithDefaultError<()> {
    EditCommand::execute_with_editor(client, Some(42), None, None, None, None, None, |base| {
        let text = String::from_utf8(Parcel::serialize(base)).unwrap();
        TimeEntry::deserialize(transform(text).into_bytes(), base)
    })
    .await
}

const GET: &str = "GET /me/time_entries/42";
const PROJECTS: &str = "GET /me/projects";
const TASKS: &str = "GET /me/tasks";
const PUT: &str = "PUT /workspaces/73/time_entries/42";
const DELETE: &str = "DELETE /workspaces/73/time_entries/42";

#[tokio::test]
async fn explicit_id_edit_old_unassigned_entry_uses_two_requests_and_preserves_fields() {
    let mut raw = entry(None, None);
    raw["tags"] = Value::Null;
    raw["duration"] = json!(3599); // A description edit must not rewrite untouched duration.
    let mut server = server(2, raw.clone(), projects(), tasks()).await;
    edit(server.client(), description()).await.unwrap();
    raw["description"] = json!("updated");
    assert_eq!(written(&finish(&mut server, &[GET, PUT]).await), raw);
}

#[tokio::test]
async fn explicit_id_delete_uses_raw_nondefault_workspace_and_minimal_display_reads() {
    for (project, task, paths) in [
        (None, None, vec![GET, DELETE]),
        (Some(10), None, vec![GET, PROJECTS, DELETE]),
        (Some(10), Some(11), vec![GET, PROJECTS, TASKS, DELETE]),
        (Some(999), Some(998), vec![GET, PROJECTS, TASKS, DELETE]),
    ] {
        let mut server = server(paths.len(), entry(project, task), projects(), tasks()).await;
        DeleteCommand::execute(server.client(), 42).await.unwrap();
        finish(&mut server, &paths).await;
    }
}

#[tokio::test]
async fn explicit_id_edit_preserves_assigned_and_orphaned_raw_ids() {
    for (project, task, paths) in [
        (Some(10), None, vec![GET, PROJECTS, PUT]),
        (Some(10), Some(11), vec![GET, PROJECTS, TASKS, PUT]),
        (Some(999), Some(998), vec![GET, PROJECTS, TASKS, PUT]),
        (None, Some(998), vec![GET, PROJECTS, TASKS, PUT]),
    ] {
        let mut raw = entry(project, task);
        let mut server = server(paths.len(), raw.clone(), projects(), tasks()).await;
        edit(server.client(), description()).await.unwrap();
        raw["description"] = json!("updated");
        assert_eq!(written(&finish(&mut server, &paths).await), raw);
    }
}

#[tokio::test]
async fn explicit_id_real_404_is_not_found_but_all_other_failures_propagate() {
    for (status, body) in [
        (404, "not found"),
        (401, "denied"),
        (402, "payment"),
        (403, "denied"),
        (429, "limited"),
        (500, "broken"),
        (503, "unavailable"),
        (200, ""),
        (204, ""),
        (200, "null"),
        (200, "{}"),
        (200, "not-json"),
    ] {
        for delete in [false, true] {
            let mut server = Server::start(1, move |_| (status, body)).await;
            let result = if delete {
                DeleteCommand::execute(server.client(), 42).await
            } else {
                edit(server.client(), description()).await
            };
            assert_eq!(result.is_ok(), status == 404, "{status} {body}");
            if status >= 400 && status != 404 {
                assert!(
                    result
                        .unwrap_err()
                        .to_string()
                        .contains(&format!("HTTP {status}"))
                );
            }
            finish(&mut server, &[GET]).await;
        }
    }
}

#[tokio::test]
async fn explicit_id_fetch_network_failure_propagates() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let client = || V9ApiClient {
        http_client: Client::builder().no_proxy().build().unwrap(),
        server: crate::api::server::Server::parse(&base_url).unwrap(),
        cache: MetadataCache::disabled(),
        gate: RequestGate::disabled(),
    };
    assert!(edit(client(), description()).await.is_err());
    assert!(DeleteCommand::execute(client(), 42).await.is_err());
}

#[tokio::test]
async fn explicit_id_required_metadata_failures_prevent_writes() {
    for path in [PROJECTS, TASKS] {
        for (status, body) in [
            (401, "denied"),
            (403, "denied"),
            (429, "limited"),
            (500, "broken"),
            (200, "bad-json"),
            (200, ""),
            (200, "null"),
        ] {
            for delete in [false, true] {
                let paths = if path == PROJECTS {
                    vec![GET, PROJECTS]
                } else {
                    vec![GET, PROJECTS, TASKS]
                };
                let mut server = Server::start(paths.len(), move |request| {
                    if request.starts_with(&format!("{path} ")) {
                        (status, body.to_string())
                    } else if request.starts_with(&format!("{GET} ")) {
                        (200, entry(Some(10), Some(11)).to_string())
                    } else if request.starts_with(&format!("{PROJECTS} ")) {
                        (200, projects().to_string())
                    } else {
                        (500, "unexpected".into())
                    }
                })
                .await;
                let result = if delete {
                    DeleteCommand::execute(server.client(), 42).await
                } else {
                    edit(server.client(), description()).await
                };
                assert!(result.is_err());
                finish(&mut server, &paths).await;
            }
        }
    }
}

#[tokio::test]
async fn explicit_id_mutation_errors_are_not_success() {
    for delete in [false, true] {
        for (status, body) in [
            (401, "denied"),
            (403, "denied"),
            (404, "gone"),
            (429, "limited"),
            (500, "broken"),
            (200, "bad-json"),
            (200, ""),
            (200, "null"),
        ] {
            if delete && status == 200 {
                continue;
            }
            let mut server = Server::start(2, move |request| {
                if request.starts_with(&format!("{GET} ")) {
                    (200, entry(None, None).to_string())
                } else {
                    (status, body.to_string())
                }
            })
            .await;
            let result = if delete {
                DeleteCommand::execute(server.client(), 42).await
            } else {
                edit(server.client(), description()).await
            };
            assert!(result.is_err());
            finish(&mut server, &[GET, if delete { DELETE } else { PUT }]).await;
        }
    }
}

#[tokio::test]
async fn explicit_id_invalid_flags_never_write() {
    for (flags, paths) in [
        (
            Flags {
                start: Some("invalid".into()),
                ..Default::default()
            },
            vec![GET],
        ),
        (
            Flags {
                stop: Some("invalid".into()),
                ..Default::default()
            },
            vec![GET],
        ),
        (
            Flags {
                project: Some("Missing".into()),
                ..Default::default()
            },
            vec![GET, PROJECTS],
        ),
    ] {
        let mut server = server(paths.len(), entry(None, None), projects(), tasks()).await;
        assert!(edit(server.client(), flags).await.is_err());
        finish(&mut server, &paths).await;
    }
}

#[tokio::test]
async fn explicit_id_project_flags_scope_names_and_clear_only_incompatible_tasks() {
    for (name, project, task, paths) in [
        ("", None, None, vec![GET, PUT]),
        ("Replacement", Some(20), None, vec![GET, PROJECTS, PUT]),
        (
            "Original",
            Some(10),
            Some(11),
            vec![GET, PROJECTS, TASKS, PUT],
        ),
    ] {
        let mut raw = entry(Some(10), Some(11));
        let mut server = server(paths.len(), raw.clone(), projects(), tasks()).await;
        edit(
            server.client(),
            Flags {
                project: Some(name.into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        raw["project_id"] = json!(project);
        raw["task_id"] = json!(task);
        assert_eq!(written(&finish(&mut server, &paths).await), raw);
    }
    let mut server = server(3, entry(None, None), projects(), tasks()).await;
    edit(
        server.client(),
        Flags {
            project: Some("Replacement".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        written(&finish(&mut server, &[GET, PROJECTS, PUT]).await)["project_id"],
        20
    );
}

#[tokio::test]
async fn explicit_id_timestamp_tag_and_description_flags_preserve_semantics() {
    for (start, stop, expected_stop, duration) in [
        (
            Some("2010-01-02T05:00:00+02:00"),
            Some("2010-01-02T04:30:00Z"),
            json!("2010-01-02T04:30:00Z"),
            5400,
        ),
        (None, Some(""), Value::Null, -1262401200),
    ] {
        let mut server = server(2, entry(None, None), projects(), tasks()).await;
        edit(
            server.client(),
            Flags {
                description: Some(String::new()),
                tags: Some(vec![String::new()]),
                start: start.map(str::to_owned),
                stop: stop.map(str::to_owned),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let body = written(&finish(&mut server, &[GET, PUT]).await);
        assert_eq!(body["description"], "");
        assert_eq!(body["tags"], json!([]));
        assert_eq!(body["stop"], expected_stop);
        assert_eq!(body["duration"], duration);
        assert_eq!(body["billable"], true);
    }
}

#[tokio::test]
async fn explicit_id_editor_preserves_unchanged_visible_and_hidden_associations() {
    for (project, task, paths) in [
        (None, None, vec![GET, PUT]),
        (Some(10), Some(11), vec![GET, PROJECTS, TASKS, PUT]),
        (Some(999), Some(998), vec![GET, PROJECTS, TASKS, PUT]),
        (None, Some(998), vec![GET, PROJECTS, TASKS, PUT]),
    ] {
        let mut raw = entry(project, task);
        raw["tags"] = Value::Null;
        raw["duration"] = json!(3599);
        let mut server = server(paths.len(), raw.clone(), projects(), tasks()).await;
        editor(server.client(), |text| {
            if project == Some(10) {
                assert!(text.contains("Project: Original\nTask: Task\n"));
            }
            text.replace("Description: old entry", "Description: updated")
        })
        .await
        .unwrap();
        raw["description"] = json!("updated");
        assert_eq!(written(&finish(&mut server, &paths).await), raw);
    }
}

#[tokio::test]
async fn explicit_id_editor_resolves_project_and_task_names_in_scope() {
    for (project, task) in [(None, None), (Some(10), Some(11))] {
        let mut server = server(4, entry(project, task), projects(), tasks()).await;
        editor(server.client(), |text| {
            text.lines()
                .map(|line| {
                    if line.starts_with("Project:") {
                        "Project: Replacement"
                    } else if line.starts_with("Task:") {
                        "Task: Task"
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .await
        .unwrap();
        let body = written(&finish(&mut server, &[GET, PROJECTS, TASKS, PUT]).await);
        assert_eq!(body["project_id"], 20);
        assert_eq!(body["task_id"], 21);
    }
}

#[tokio::test]
async fn explicit_id_editor_explicit_clear_removes_visible_associations() {
    let mut server = server(4, entry(Some(10), Some(11)), projects(), tasks()).await;
    editor(server.client(), |text| {
        text.replace("Project: Original", "Project:")
            .replace("Task: Task", "Task:")
    })
    .await
    .unwrap();
    let body = written(&finish(&mut server, &[GET, PROJECTS, TASKS, PUT]).await);
    assert_eq!(body["project_id"], Value::Null);
    assert_eq!(body["task_id"], Value::Null);
}

#[tokio::test]
async fn explicit_id_editor_rejects_invalid_buffers_and_incompatible_or_hidden_tasks() {
    for (project, task, from, to, paths) in [
        (None, None, "Billable: true", "Billable: invalid", vec![GET]),
        (None, None, "Start: 2010", "Start: invalid", vec![GET]),
        (None, None, "Stop: 2010", "Stop: invalid", vec![GET]),
        (
            None,
            None,
            "Project: ",
            "Project: Missing",
            vec![GET, PROJECTS],
        ),
        (None, None, "Task: ", "Task: Task", vec![GET]),
        (
            Some(10),
            Some(11),
            "Project: Original",
            "Project:",
            vec![GET, PROJECTS, TASKS],
        ),
        (
            Some(10),
            Some(11),
            "Task: Task",
            "Task: Other",
            vec![GET, PROJECTS, TASKS],
        ),
        (
            Some(10),
            Some(998),
            "Project: Original",
            "Project: Replacement",
            vec![GET, PROJECTS, TASKS],
        ),
        (
            Some(999),
            Some(998),
            "Project: ",
            "Project: Replacement",
            vec![GET, PROJECTS, TASKS],
        ),
    ] {
        let mut server = server(paths.len(), entry(project, task), projects(), tasks()).await;
        assert!(
            editor(server.client(), |text| text.replace(from, to))
                .await
                .is_err(),
            "{from} -> {to}"
        );
        finish(&mut server, &paths).await;
    }
}

#[tokio::test]
async fn explicit_id_editor_does_not_reassign_visible_task_without_compatible_match() {
    let mut server = server(
        3,
        entry(Some(10), Some(11)),
        projects(),
        json!([
            {"id": 11, "name": "Task", "workspace_id": 73, "project_id": 10}
        ]),
    )
    .await;
    assert!(
        editor(server.client(), |text| text
            .replace("Project: Original", "Project: Replacement"))
        .await
        .is_err()
    );
    finish(&mut server, &[GET, PROJECTS, TASKS]).await;
}

#[tokio::test]
async fn explicit_id_empty_metadata_keeps_orphaned_ids_in_flag_and_editor_writes() {
    for in_editor in [false, true] {
        let mut raw = entry(Some(10), Some(11));
        let mut server = server(4, raw.clone(), json!([]), json!([])).await;
        if in_editor {
            editor(server.client(), |text| text.replace("old entry", "updated"))
                .await
                .unwrap();
        } else {
            edit(server.client(), description()).await.unwrap();
        }
        raw["description"] = json!("updated");
        assert_eq!(
            written(&finish(&mut server, &[GET, PROJECTS, TASKS, PUT]).await),
            raw
        );
    }
}

#[tokio::test]
async fn no_id_edit_keeps_current_else_latest_selection_and_uses_raw_entry() {
    for running in [false, true] {
        let mut current = entry(None, None);
        current["id"] = json!(12);
        if running {
            current["stop"] = Value::Null;
            current["duration"] = json!(-1262401200);
        }
        let mut latest = entry(None, None);
        latest["id"] = json!(13);
        latest["start"] = json!("2026-01-01T00:00:00Z");
        latest["stop"] = json!("2026-01-01T01:00:00Z");
        let selected = if running { 12 } else { 13 };
        let mut server = Server::start(3, move |request| {
            if request.starts_with("GET /me/time_entries ") {
                (200, json!([current, latest]).to_string())
            } else if request.starts_with(&format!("GET /me/time_entries/{selected} ")) {
                (
                    200,
                    if running {
                        current.to_string()
                    } else {
                        latest.to_string()
                    },
                )
            } else if request.starts_with(&format!("PUT /workspaces/73/time_entries/{selected} ")) {
                (200, latest.to_string())
            } else {
                (500, "unexpected".into())
            }
        })
        .await;
        EditCommand::execute(
            server.client(),
            None,
            Some("updated".into()),
            None,
            None,
            None,
            None,
        )
        .await
        .unwrap();
        let requests = server.finish().await;
        let mut routes: Vec<_> = requests
            .iter()
            .map(|r| r.lines().next().unwrap().to_string())
            .collect();
        routes.sort();
        let mut expected = vec![
            "GET /me/time_entries HTTP/1.1".to_string(),
            format!("GET /me/time_entries/{selected} HTTP/1.1"),
            format!("PUT /workspaces/73/time_entries/{selected} HTTP/1.1"),
        ];
        expected.sort();
        assert_eq!(routes, expected);
        let body = written(&requests);
        assert_eq!(body["id"], selected);
        assert_eq!(body["user_id"], 200);
        assert!(body.get("uid").is_none());
    }
}

#[tokio::test]
async fn explicit_id_ambiguous_names_fail_without_writing() {
    let duplicate_projects = json!([
        project(20, 73, "Replacement"),
        project(25, 73, "Replacement")
    ]);
    let mut server = server(2, entry(None, None), duplicate_projects, tasks()).await;
    let error = edit(
        server.client(),
        Flags {
            project: Some("Replacement".into()),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("ambiguous"));
    finish(&mut server, &[GET, PROJECTS]).await;

    let duplicate_tasks = json!([
        {"id": 21, "name": "Task", "workspace_id": 73, "project_id": 20},
        {"id": 22, "name": "Task", "workspace_id": 73, "project_id": 20}
    ]);
    let mut server = self::server(3, entry(Some(20), None), projects(), duplicate_tasks).await;
    let error = editor(server.client(), |text| text.replace("Task: ", "Task: Task"))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("ambiguous"));
    finish(&mut server, &[GET, PROJECTS, TASKS]).await;
}

#[tokio::test]
async fn explicit_id_editor_failure_and_invalid_utf8_never_write() {
    for invalid_utf8 in [false, true] {
        let mut server = server(1, entry(None, None), projects(), tasks()).await;
        let result = EditCommand::execute_with_editor(
            server.client(),
            Some(42),
            None,
            None,
            None,
            None,
            None,
            |base| {
                if invalid_utf8 {
                    TimeEntry::deserialize(vec![0xff], base)
                } else {
                    Err(Box::new(std::io::Error::other("editor failed")))
                }
            },
        )
        .await;
        assert!(result.is_err());
        finish(&mut server, &[GET]).await;
    }
}

#[tokio::test]
async fn no_id_edit_propagates_mutation_failure() {
    let mut server = Server::start(3, |request| {
        if request.starts_with("GET /me/time_entries ") {
            (200, json!([entry(None, None)]).to_string())
        } else if request.starts_with("PUT /workspaces/73/time_entries/42 ") {
            (403, "denied".into())
        } else if request.starts_with("GET /me/time_entries/42 ") {
            (200, entry(None, None).to_string())
        } else {
            (500, "unexpected".into())
        }
    })
    .await;
    let result = EditCommand::execute(
        server.client(),
        None,
        Some("updated".into()),
        None,
        None,
        None,
        None,
    )
    .await;
    assert!(result.unwrap_err().to_string().contains("HTTP 403"));
    let requests = server.finish().await;
    let mut routes: Vec<_> = requests.iter().map(|r| r.lines().next().unwrap()).collect();
    routes.sort();
    assert_eq!(
        routes,
        [
            "GET /me/time_entries HTTP/1.1",
            "GET /me/time_entries/42 HTTP/1.1",
            "PUT /workspaces/73/time_entries/42 HTTP/1.1",
        ]
    );
}

fn with_owner_fields(mut raw: Value, owner_fields: Value) -> Value {
    let fields = raw.as_object_mut().unwrap();
    fields.remove("user_id");
    fields.remove("uid");
    fields.extend(owner_fields.as_object().unwrap().clone());
    raw
}

#[tokio::test]
async fn explicit_id_flag_and_editor_edits_preserve_canonical_or_legacy_owner() {
    for owner_fields in [
        json!({"user_id": 200}),
        json!({"uid": 200}),
        json!({"user_id": 200, "uid": 200}),
        json!({"user_id": null, "uid": 200}),
        json!({"user_id": 200, "uid": null}),
    ] {
        for in_editor in [false, true] {
            let raw = with_owner_fields(entry(None, None), owner_fields.clone());
            let mut server = server(2, raw.clone(), projects(), tasks()).await;
            if in_editor {
                editor(server.client(), |text| text.replace("old entry", "updated"))
                    .await
                    .unwrap();
            } else {
                edit(server.client(), description()).await.unwrap();
            }
            let mut expected = with_owner_fields(raw, json!({"user_id": 200}));
            expected["description"] = json!("updated");
            // No /me lookup: the fetched entry, not the requester's identity, supplies ownership.
            assert_eq!(written(&finish(&mut server, &[GET, PUT]).await), expected);
        }
    }
}

#[tokio::test]
async fn explicit_id_unknown_or_conflicting_owner_fails_before_metadata_editor_or_write() {
    for (owner_fields, reason) in [
        (json!({}), "no user_id or uid"),
        (json!({"user_id": null}), "no user_id or uid"),
        (json!({"uid": null}), "no user_id or uid"),
        (json!({"user_id": null, "uid": null}), "no user_id or uid"),
        (
            json!({"user_id": 200, "uid": 201}),
            "conflicting user_id and uid",
        ),
        (json!({"user_id": 0}), "invalid owner ID"),
        (json!({"uid": -1}), "invalid owner ID"),
    ] {
        for in_editor in [false, true] {
            let raw = with_owner_fields(entry(Some(10), Some(11)), owner_fields.clone());
            let mut server = server(1, raw, projects(), tasks()).await;
            let error = EditCommand::execute_with_editor(
                server.client(),
                Some(42),
                (!in_editor).then(|| "updated".into()),
                None,
                None,
                None,
                None,
                |_| panic!("unsafe ownership must be rejected before opening the editor"),
            )
            .await
            .unwrap_err()
            .to_string();
            assert!(
                error.contains("Cannot safely edit time entry 42"),
                "{error}"
            );
            assert!(error.contains(reason), "{error}");
            assert!(
                error.contains("verify ownership and edit in Toggl"),
                "{error}"
            );
            finish(&mut server, &[GET]).await;
        }
    }
}

#[tokio::test]
async fn explicit_id_delete_does_not_require_or_resolve_ownership() {
    for owner_fields in [
        json!({}),
        json!({"user_id": null, "uid": null}),
        json!({"user_id": 200, "uid": 201}),
    ] {
        let raw = with_owner_fields(entry(None, None), owner_fields);
        let mut server = server(2, raw, projects(), tasks()).await;
        DeleteCommand::execute(server.client(), 42).await.unwrap();
        finish(&mut server, &[GET, DELETE]).await;
    }
}

#[tokio::test]
async fn creation_payloads_and_public_domain_json_do_not_inherit_direct_entry_owner() {
    for domain_create in [false, true] {
        let raw = with_owner_fields(entry(None, None), json!({"user_id": 200, "uid": 200}));
        let response = raw.clone();
        let mut server = Server::start(2, move |request| match request.lines().next().unwrap() {
            "GET /me/time_entries/42 HTTP/1.1" | "POST /time_entries HTTP/1.1" => {
                (200, response.to_string())
            }
            _ => (500, "unexpected request".into()),
        })
        .await;
        let client = server.client();
        let fetched = client.get_time_entry(42).await.unwrap().unwrap();
        assert_eq!(fetched.owner_for_update().unwrap(), 200);
        if domain_create {
            let displayed = TimerContext::default().hydrate_time_entry(&fetched.entry);
            let domain_json = serde_json::to_value(&displayed).unwrap();
            assert!(domain_json.get("user_id").is_none());
            assert!(domain_json.get("uid").is_none());
            client.create_time_entry(displayed).await.unwrap();
        } else {
            client
                .create_network_time_entry(fetched.entry)
                .await
                .unwrap();
        }
        let requests = finish(&mut server, &[GET, "POST /time_entries"]).await;
        let body: Value =
            serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1).unwrap();
        // Full-body equality also guards all preexisting creation fields.
        assert_eq!(body, with_owner_fields(raw, json!({})));
    }
}

#[test]
fn update_payloads_omit_an_unknown_client_name() {
    let mut source = entry(Some(10), None);
    source.as_object_mut().unwrap().remove("created_with");
    let entry: NetworkTimeEntry = serde_json::from_value(source).unwrap();
    let body = serde_json::to_value(NetworkUpdateTimeEntry { entry, user_id: 1 }).unwrap();
    assert!(body.get("created_with").is_none());
    assert_eq!(body["project_id"], 10);
    assert!(body["task_id"].is_null());
}

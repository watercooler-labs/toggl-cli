use super::*;
use crate::{
    arguments::EntryArgs,
    commands::{cont::ContinueCommand, start::StartCommand},
    models::TimeEntry,
    picker::{ItemPicker, PickableItem, PickableItemKey, PickableItemKind},
    test_support::CancelPicker,
};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

mod log;

fn bootstrap() -> Value {
    json!({
        "api_token": "must-not-be-retained",
        "default_workspace_id": 1,
        "clients": [{"id": 7, "name": "Client", "wid": 1}],
        "projects": [{"id": 10, "name": "Project", "workspace_id": 1, "client_id": 7,
            "is_private": false, "active": true, "at": "2026-01-01T00:00:00Z",
            "created_at": "2026-01-01T00:00:00Z", "color": "#ffffff", "billable": false}],
        "tasks": [{"id": 11, "name": "Task", "workspace_id": 1, "project_id": 10}],
        "workspaces": [{"id": 1, "name": "Workspace", "admin": true}],
        "tags": null,
        // Deliberately not a valid history response. Bootstrap history is never consulted.
        "time_entries": [{"id": 999}]
    })
}

fn entry(id: i64, running: bool) -> Value {
    json!({"id": id, "description": format!("entry {id}"), "workspace_id": 1,
        "user_id": 200, "uid": 200,
        "start": "2026-01-01T00:00:00Z",
        "stop": if running { Value::Null } else { json!("2026-01-01T00:01:00Z") },
        "duration": if running { -1 } else { 60 }, "billable": true,
        "project_id": 90, "task_id": 91, "tags": ["retained"]})
}

fn request_path(request: &str) -> &str {
    request.split_whitespace().nth(1).unwrap()
}

fn request_lines(requests: &[String]) -> Vec<&str> {
    requests.iter().map(|r| r.lines().next().unwrap()).collect()
}

fn request_body(request: &str) -> Value {
    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap()
}

struct DelayedPicker {
    selected: Arc<AtomicBool>,
    key: PickableItemKey,
}

impl ItemPicker for DelayedPicker {
    fn pick(&self, items: Vec<PickableItem>) -> ResultWithDefaultError<PickableItemKey> {
        assert!(!items.is_empty());
        std::thread::sleep(Duration::from_millis(10));
        self.selected.store(true, Ordering::SeqCst);
        Ok(PickableItemKey {
            id: self.key.id,
            kind: self.key.kind,
        })
    }
}

#[tokio::test]
async fn start_cold_requests_recheck_current_after_picker_and_only_patch_stop() {
    for running in [false, true] {
        let selected = Arc::new(AtomicBool::new(false));
        let observed = selected.clone();
        let mut server = Server::start(if running { 4 } else { 3 }, move |request| {
            let body = match request_path(request) {
                "/me?with_related_data=true" => bootstrap(),
                "/me/time_entries/current" => {
                    assert!(
                        observed.load(Ordering::SeqCst),
                        "current was read before selection"
                    );
                    if running {
                        entry(42, true)
                    } else {
                        Value::Null
                    }
                }
                "/workspaces/1/time_entries/42/stop" => {
                    assert!(request.starts_with("PATCH "));
                    assert!(request.split_once("\r\n\r\n").unwrap().1.is_empty());
                    entry(42, false)
                }
                "/time_entries" => {
                    assert!(request.starts_with("POST "));
                    let body = request_body(request);
                    assert_eq!(body["project_id"], 10);
                    assert_eq!(body["task_id"], 11);
                    assert_eq!(body["workspace_id"], 1);
                    assert!(body["duration"].as_i64().unwrap() < 0);
                    assert!(body["stop"].is_null());
                    entry(43, true)
                }
                path => panic!("unexpected request {path}"),
            };
            (200, body.to_string())
        })
        .await;
        StartCommand::execute_with_config(
            server.client(),
            Box::new(DelayedPicker {
                selected,
                key: PickableItemKey {
                    id: 11,
                    kind: PickableItemKind::Task,
                },
            }),
            EntryArgs {
                description: Some("new timer".into()),
                ..Default::default()
            },
            true,
            |_| Ok(TimeEntry::default()),
        )
        .await
        .unwrap();
        let requests = server.finish().await;
        let mut expected = vec![
            "GET /me?with_related_data=true HTTP/1.1",
            "GET /me/time_entries/current HTTP/1.1",
        ];
        if running {
            expected.push("PATCH /workspaces/1/time_entries/42/stop HTTP/1.1");
        }
        expected.push("POST /time_entries HTTP/1.1");
        assert_eq!(request_lines(&requests), expected);
    }
}

#[tokio::test]
async fn continue_cold_requests_use_dedicated_history_and_preserve_unhydrated_ids() {
    for running in [false, true] {
        for (interactive, verbose) in [(false, false), (true, false), (true, true)] {
            let selected = Arc::new(AtomicBool::new(false));
            let observed = selected.clone();
            let mut server = Server::start(if running { 5 } else { 4 }, move |request| {
                let body = match request_path(request) {
                    "/me?with_related_data=true" => bootstrap(),
                    "/me/time_entries" => json!([entry(40, true), entry(41, false)]),
                    "/me/time_entries/current" => {
                        if interactive {
                            assert!(observed.load(Ordering::SeqCst));
                        }
                        // The running timer changed while the user was choosing.
                        if running {
                            entry(42, true)
                        } else {
                            Value::Null
                        }
                    }
                    "/workspaces/1/time_entries/42/stop" => {
                        assert!(request.starts_with("PATCH "));
                        assert!(request.split_once("\r\n\r\n").unwrap().1.is_empty());
                        entry(42, false)
                    }
                    "/time_entries" => {
                        assert!(request.starts_with("POST "));
                        let body = request_body(request);
                        assert!(body.get("user_id").is_none());
                        assert!(body.get("uid").is_none());
                        assert_eq!(body["description"], "entry 41");
                        assert_eq!(body["project_id"], 90);
                        assert_eq!(body["task_id"], 91);
                        assert_eq!(body["tags"], json!(["retained"]));
                        assert_eq!(body["billable"], true);
                        assert_eq!(body["workspace_id"], 1);
                        assert!(body["duration"].as_i64().unwrap() < 0);
                        assert!(body["stop"].is_null());
                        entry(43, true)
                    }
                    path => panic!("unexpected request {path}"),
                };
                (200, body.to_string())
            })
            .await;
            let picker = interactive.then(|| {
                Box::new(DelayedPicker {
                    selected,
                    key: PickableItemKey {
                        id: 41,
                        kind: PickableItemKind::TimeEntry,
                    },
                }) as Box<dyn ItemPicker>
            });
            ContinueCommand::execute(server.client(), picker, verbose)
                .await
                .unwrap();
            let requests = server.finish().await;
            let mut expected = vec![
                "GET /me?with_related_data=true HTTP/1.1",
                "GET /me/time_entries HTTP/1.1",
                "GET /me/time_entries/current HTTP/1.1",
            ];
            if running {
                expected.push("PATCH /workspaces/1/time_entries/42/stop HTTP/1.1");
            }
            expected.push("POST /time_entries HTTP/1.1");
            assert_eq!(request_lines(&requests), expected);
        }
    }
}

#[tokio::test]
async fn continue_by_id_reads_the_source_directly_and_starts_a_new_timer() {
    let mut server = Server::start(5, |request| {
        let body = match request_path(request) {
            "/me/time_entries/4200000001" => {
                let mut source = entry(4_200_000_001, false);
                source["workspace_id"] = json!(73);
                source["created_with"] = json!("another client");
                source
            }
            "/me?with_related_data=true" => bootstrap(),
            "/me/time_entries/current" => entry(42, true),
            "/workspaces/1/time_entries/42/stop" => entry(42, false),
            "/time_entries" => entry(43, true),
            path => panic!("unexpected request {path}"),
        };
        (200, body.to_string())
    })
    .await;
    ContinueCommand::execute_by_id(server.client(), 4_200_000_001)
        .await
        .unwrap();
    let requests = server.finish().await;
    assert_eq!(
        request_lines(&requests),
        [
            "GET /me/time_entries/4200000001 HTTP/1.1",
            "GET /me?with_related_data=true HTTP/1.1",
            "GET /me/time_entries/current HTTP/1.1",
            "PATCH /workspaces/1/time_entries/42/stop HTTP/1.1",
            "POST /time_entries HTTP/1.1",
        ]
    );
    let body = request_body(&requests[4]);
    assert_eq!(body["description"], "entry 4200000001");
    assert_eq!(body["workspace_id"], 73);
    assert_eq!(body["project_id"], 90);
    assert_eq!(body["task_id"], 91);
    assert_eq!(body["tags"], json!(["retained"]));
    assert_eq!(body["billable"], true);
    assert_ne!(body["id"], 4_200_000_001_i64);
    assert!(body.get("user_id").is_none());
    assert!(body.get("uid").is_none());
    assert_eq!(body["created_with"], crate::constants::CLIENT_NAME);
    assert!(body["stop"].is_null());
    let start: Timestamp = body["start"].as_str().unwrap().parse().unwrap();
    assert_eq!(body["duration"], -start.as_second());
}

#[tokio::test]
async fn continue_by_id_never_falls_back_or_stops_on_an_unusable_source() {
    for (status, body, should_fail) in [
        (404, "not found".to_string(), false),
        (200, entry(41, true).to_string(), false),
        (503, "unavailable".to_string(), true),
        (200, "null".to_string(), true),
    ] {
        let mut server = Server::start(1, move |_| (status, body.clone())).await;
        let result = ContinueCommand::execute_by_id(server.client(), 41).await;
        assert_eq!(result.is_err(), should_fail, "{status}: {result:?}");
        assert_eq!(
            request_lines(&server.finish().await),
            ["GET /me/time_entries/41 HTTP/1.1"]
        );
    }
}

#[tokio::test]
async fn start_validation_and_cancellation_make_no_mutations() {
    for case in [
        "project",
        "task",
        "task-without-project",
        "config",
        "workspace",
        "cancel",
    ] {
        let mut server = Server::start(1, |request| {
            assert_eq!(request_path(request), "/me?with_related_data=true");
            (200, bootstrap().to_string())
        })
        .await;
        let result = StartCommand::execute_with_config(
            server.client(),
            Box::new(CancelPicker),
            EntryArgs {
                project: match case {
                    "project" => Some("missing".into()),
                    "task" => Some("Project".into()),
                    _ => None,
                },
                task: matches!(case, "task" | "task-without-project").then(|| "missing".into()),
                ..Default::default()
            },
            case == "cancel",
            |entities| match case {
                "config" => Err(Box::new(std::io::Error::other("malformed config"))),
                "workspace" => toml::from_str::<crate::config::model::TrackConfig>(
                    "['*']\nworkspace = 'missing'",
                )
                .unwrap()
                .get_default_entry(entities),
                _ => Ok(TimeEntry::default()),
            },
        )
        .await;
        assert!(result.is_err(), "case {case}");
        let requests = server.finish().await;
        assert_eq!(
            request_lines(&requests),
            ["GET /me?with_related_data=true HTTP/1.1"]
        );
    }
}

#[tokio::test]
async fn continue_empty_running_only_and_cancelled_history_never_stop() {
    for case in ["empty", "running-only", "cancel"] {
        let mut server = Server::start(2, move |request| {
            let body = match request_path(request) {
                "/me?with_related_data=true" => bootstrap(),
                "/me/time_entries" => match case {
                    "empty" => json!([]),
                    "running-only" => json!([entry(40, true)]),
                    _ => json!([entry(41, false)]),
                },
                path => panic!("unexpected request {path}"),
            };
            (200, body.to_string())
        })
        .await;
        let result = ContinueCommand::execute(
            server.client(),
            (case == "cancel").then(|| Box::new(CancelPicker) as Box<dyn ItemPicker>),
            false,
        )
        .await;
        assert_eq!(result.is_err(), case == "cancel");
        let requests = server.finish().await;
        assert_eq!(
            request_lines(&requests),
            [
                "GET /me?with_related_data=true HTTP/1.1",
                "GET /me/time_entries HTTP/1.1"
            ]
        );
    }
}

#[tokio::test]
async fn timer_context_accepts_null_or_absent_collections_without_retaining_secrets_or_history() {
    for body in [
        json!({"default_workspace_id": 1, "workspaces": [{"id": 1, "name": "Workspace", "admin": true, "organization_id": 1}]}),
        json!({"default_workspace_id": 1, "clients": null, "projects": null, "tasks": null,
            "tags": null, "workspaces": [{"id": 1, "name": "Workspace", "admin": true, "organization_id": 1}], "time_entries": null, "api_token": "secret"}),
        bootstrap(),
    ] {
        let populated = body["projects"].is_array();
        let mut server = Server::start(1, move |_| (200, body.to_string())).await;
        let context = server.client().get_timer_context().await.unwrap();
        assert_eq!(context.default_workspace_id, 1);
        assert_eq!(context.projects.len(), usize::from(populated));
        assert_eq!(context.tasks.len(), usize::from(populated));
        if populated {
            assert_eq!(
                context.projects[&10].client.as_ref().unwrap().name,
                "Client"
            );
            assert_eq!(context.tasks[&11].project.id, 10);
            assert_eq!(context.workspaces[0].name, "Workspace");
        }
        let entities = context.into_entities();
        assert!(entities.time_entries.is_empty());
        assert!(
            !serde_json::to_string(&entities)
                .unwrap()
                .contains("api_token")
        );
        let requests = server.finish().await;
        assert_eq!(
            request_lines(&requests),
            ["GET /me?with_related_data=true HTTP/1.1"]
        );
    }
}

#[tokio::test]
async fn start_and_continue_propagate_http_failures_and_never_create_after_failed_stop() {
    for start in [false, true] {
        for failure in ["bootstrap", "history", "current", "stop", "create"] {
            if start && failure == "history" {
                continue;
            }
            let expected = match failure {
                "bootstrap" => 1,
                "history" => 2,
                "current" => 2 + usize::from(!start),
                "stop" => 3 + usize::from(!start),
                _ => 4 + usize::from(!start),
            };
            let mut server = Server::start(expected, move |request| {
                let (stage, body) = match request_path(request) {
                    "/me?with_related_data=true" => ("bootstrap", bootstrap()),
                    "/me/time_entries" => ("history", json!([entry(41, false)])),
                    "/me/time_entries/current" => ("current", entry(42, true)),
                    "/workspaces/1/time_entries/42/stop" => ("stop", entry(42, false)),
                    "/time_entries" => ("create", entry(43, true)),
                    path => panic!("unexpected request {path}"),
                };
                if stage == failure {
                    (503, "unavailable".to_string())
                } else {
                    (200, body.to_string())
                }
            })
            .await;
            let result = if start {
                StartCommand::execute_with_config(
                    server.client(),
                    Box::new(CancelPicker),
                    EntryArgs::default(),
                    false,
                    |_| Ok(TimeEntry::default()),
                )
                .await
            } else {
                ContinueCommand::execute(server.client(), None, false).await
            };
            assert!(result.unwrap_err().to_string().contains("HTTP 503"));
            let requests = server.finish().await;
            assert_eq!(
                requests.iter().filter(|r| r.starts_with("POST ")).count(),
                usize::from(failure == "create")
            );
        }
    }
}

#[tokio::test]
async fn start_accepts_null_metadata_and_unnamed_current_timer() {
    let mut server = Server::start(4, |request| {
        let body = match request_path(request) {
            "/me?with_related_data=true" => json!({"default_workspace_id": 17,
                "clients": null, "projects": null, "tasks": null,
                "workspaces": [{"id": 1, "name": "Workspace", "admin": true, "organization_id": 1}]}),
            "/me/time_entries/current" | "/workspaces/1/time_entries/42/stop" => {
                let mut entry = entry(42, request.starts_with("GET "));
                entry["description"] = Value::Null;
                entry
            }
            "/time_entries" => {
                let body = request_body(request);
                assert_eq!(body["workspace_id"], 17);
                assert!(body["project_id"].is_null());
                assert!(body["task_id"].is_null());
                entry(43, true)
            }
            path => panic!("unexpected request {path}"),
        };
        (200, body.to_string())
    })
    .await;
    StartCommand::execute_with_config(
        server.client(),
        Box::new(CancelPicker),
        EntryArgs::default(),
        false,
        |_| Ok(TimeEntry::default()),
    )
    .await
    .unwrap();
    let requests = server.finish().await;
    assert_eq!(
        request_lines(&requests),
        [
            "GET /me?with_related_data=true HTTP/1.1",
            "GET /me/time_entries/current HTTP/1.1",
            "PATCH /workspaces/1/time_entries/42/stop HTTP/1.1",
            "POST /time_entries HTTP/1.1"
        ]
    );
}

#[tokio::test]
async fn running_and_standalone_stop_null_current_need_only_one_read() {
    use crate::commands::{
        running::RunningTimeEntryCommand,
        stop::{StopCommand, StopCommandOrigin},
    };
    for stop in [false, true] {
        let mut server = Server::start(1, |_| (200, "null")).await;
        if stop {
            assert!(
                StopCommand::execute(&server.client(), StopCommandOrigin::CommandLine)
                    .await
                    .unwrap()
                    .is_none()
            );
        } else {
            RunningTimeEntryCommand::execute(server.client())
                .await
                .unwrap();
        }
        assert_eq!(
            request_lines(&server.finish().await),
            ["GET /me/time_entries/current HTTP/1.1"]
        );
    }
}

#[tokio::test]
async fn running_and_standalone_stop_fetch_metadata_only_for_assigned_timers() {
    use crate::commands::{
        running::RunningTimeEntryCommand,
        stop::{StopCommand, StopCommandOrigin},
    };
    for stop in [false, true] {
        for (project_id, task_id) in [
            (None, None),
            (Some(10), None),
            (Some(10), Some(11)),
            (None, Some(11)),
            (Some(90), Some(91)),
        ] {
            let assigned = project_id.is_some() || task_id.is_some();
            let mut server = Server::start(
                1 + usize::from(assigned) + usize::from(stop),
                move |request| {
                    let body = match request_path(request) {
                        "/me?with_related_data=true" => bootstrap(),
                        "/me/time_entries/current" | "/workspaces/1/time_entries/42/stop" => {
                            let stopping = request_path(request).ends_with("/stop");
                            let mut body = entry(42, !stopping);
                            body["project_id"] = json!(project_id);
                            body["task_id"] = json!(task_id);
                            if stopping {
                                assert!(request.starts_with("PATCH "));
                                assert!(request.split_once("\r\n\r\n").unwrap().1.is_empty());
                                // The authoritative response can differ from the original current read.
                                body["description"] = json!("server description");
                                body["start"] = json!("2026-01-01T00:00:10Z");
                                body["stop"] = json!("2026-01-01T00:01:43Z");
                                body["duration"] = json!(93);
                            }
                            body
                        }
                        path => panic!("unexpected request {path}"),
                    };
                    (200, body.to_string())
                },
            )
            .await;
            if stop {
                let stopped =
                    StopCommand::execute(&server.client(), StopCommandOrigin::CommandLine)
                        .await
                        .unwrap()
                        .unwrap();
                assert_eq!(stopped.id, 42);
                assert_eq!(stopped.description, "server description");
                assert_eq!(stopped.start.to_string(), "2026-01-01T00:00:10Z");
                assert_eq!(stopped.stop.unwrap().to_string(), "2026-01-01T00:01:43Z");
                assert_eq!(stopped.duration, 93);
                assert!(stopped.billable);
                assert_eq!(stopped.tags, ["retained"]);
                assert_eq!(
                    stopped.project.as_ref().map(|p| p.id),
                    project_id.filter(|id| *id == 10)
                );
                assert_eq!(
                    stopped.task.as_ref().map(|t| t.id),
                    task_id.filter(|id| *id == 11)
                );
                if project_id == Some(10) {
                    assert!(stopped.to_string().contains("Project"));
                }
                if task_id == Some(11) {
                    assert!(stopped.to_string().contains("Task"));
                }
            } else {
                RunningTimeEntryCommand::execute(server.client())
                    .await
                    .unwrap();
            }
            let mut expected = vec!["GET /me/time_entries/current HTTP/1.1"];
            if assigned {
                expected.push("GET /me?with_related_data=true HTTP/1.1");
            }
            if stop {
                expected.push("PATCH /workspaces/1/time_entries/42/stop HTTP/1.1");
            }
            assert_eq!(request_lines(&server.finish().await), expected);
        }
    }
}

#[tokio::test]
async fn running_and_standalone_stop_propagate_errors_without_extra_requests() {
    use crate::commands::{
        running::RunningTimeEntryCommand,
        stop::{StopCommand, StopCommandOrigin},
    };
    for stop in [false, true] {
        let mut paths = vec!["/me/time_entries/current", "/me?with_related_data=true"];
        if stop {
            paths.push("/workspaces/1/time_entries/42/stop");
        }
        for (index, failing_path) in paths.clone().into_iter().enumerate() {
            let mut server = Server::start(index + 1, move |request| {
                let path = request_path(request);
                if path == failing_path {
                    return (503, "unavailable".to_string());
                }
                let body = match path {
                    "/me/time_entries/current" => entry(42, true),
                    "/me?with_related_data=true" => bootstrap(),
                    path => panic!("unexpected request {path}"),
                };
                (200, body.to_string())
            })
            .await;
            let error = if stop {
                StopCommand::execute(&server.client(), StopCommandOrigin::CommandLine)
                    .await
                    .unwrap_err()
            } else {
                RunningTimeEntryCommand::execute(server.client())
                    .await
                    .unwrap_err()
            };
            assert!(error.to_string().contains("HTTP 503"));
            assert!(error.to_string().contains("unavailable"));
            let expected: Vec<_> = paths[..=index]
                .iter()
                .map(|path| {
                    format!(
                        "{} {path} HTTP/1.1",
                        if path.ends_with("/stop") {
                            "PATCH"
                        } else {
                            "GET"
                        }
                    )
                })
                .collect();
            assert_eq!(request_lines(&server.finish().await), expected);
        }
    }
}

#[tokio::test]
async fn standalone_stop_null_metadata_keeps_raw_ids_out_of_mutation_payloads() {
    use crate::commands::stop::{StopCommand, StopCommandOrigin};
    let mut server = Server::start(3, |request| {
        let body = match request_path(request) {
            "/me/time_entries/current" => entry(42, true),
            "/me?with_related_data=true" => {
                json!({"default_workspace_id": 1, "projects": null, "tasks": null,
                    "workspaces": [{"id": 1, "name": "Workspace", "admin": true, "organization_id": 1}]})
            }
            "/workspaces/1/time_entries/42/stop" => {
                assert!(request.starts_with("PATCH "));
                assert!(request.split_once("\r\n\r\n").unwrap().1.is_empty());
                entry(42, false)
            }
            path => panic!("unexpected request {path}"),
        };
        (200, body.to_string())
    })
    .await;
    let stopped = StopCommand::execute(&server.client(), StopCommandOrigin::CommandLine)
        .await
        .unwrap()
        .unwrap();
    assert!(stopped.project.is_none());
    assert!(stopped.task.is_none());
    assert_eq!(stopped.duration, 60);
    assert_eq!(
        request_lines(&server.finish().await),
        [
            "GET /me/time_entries/current HTTP/1.1",
            "GET /me?with_related_data=true HTTP/1.1",
            "PATCH /workspaces/1/time_entries/42/stop HTTP/1.1",
        ]
    );
}

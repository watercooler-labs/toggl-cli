use super::*;
use crate::arguments::{Command, CommandLineArguments};
use crate::commands::list::ListCommand;
use clap::Parser;

fn project(id: i64, name: &str, client_id: Option<i64>) -> Value {
    serde_json::json!({
        "id": id, "name": name, "workspace_id": 7, "client_id": client_id,
        "is_private": true, "active": false, "at": "2026-01-02T03:04:05Z",
        "created_at": "2025-01-02T03:04:05Z", "color": "#123456", "billable": true
    })
}

fn projects() -> Value {
    serde_json::json!([project(1, "alpha", Some(9)), project(2, "beta", None)])
}

fn tasks() -> Value {
    serde_json::json!([
        {"id": 22, "name": "shared", "workspace_id": 7, "project_id": 2},
        {"id": 12, "name": "shared", "workspace_id": 7, "project_id": 1},
        {"id": 11, "name": "shared", "workspace_id": 7, "project_id": 1},
        {"id": 33, "name": "orphan", "workspace_id": 7, "project_id": 99}
    ])
}

fn clients() -> Value {
    serde_json::json!([{"id": 9, "name": "customer", "wid": 7}])
}

fn displayed_project(mut project: Value, client: Value) -> Value {
    project.as_object_mut().unwrap().remove("client_id");
    project["client"] = client;
    project
}

fn displayed_client() -> Value {
    serde_json::json!({"id": 9, "name": "customer", "workspace_id": 7})
}

async fn server(projects: Value, tasks: Value, clients: Value, count: usize) -> Server {
    Server::start(count, move |request| {
        let body = match request.lines().next().unwrap() {
            "GET /me/projects HTTP/1.1" => &projects,
            "GET /me/tasks HTTP/1.1" => &tasks,
            "GET /me/clients HTTP/1.1" => &clients,
            _ => return (500, "unexpected request".to_string()),
        };
        (200, body.to_string())
    })
    .await
}

async fn list(
    client: V9ApiClient,
    args: &[&str],
    output: &mut Vec<u8>,
) -> ResultWithDefaultError<()> {
    let args = CommandLineArguments::try_parse_from(
        ["toggl", "list"].into_iter().chain(args.iter().copied()),
    )
    .unwrap();
    let Some(Command::List(args)) = args.cmd else {
        panic!("expected list command")
    };
    ListCommand::execute_to(client, args, output).await
}

async fn assert_requests(server: &mut Server, expected: &[&str]) {
    let mut requests = server
        .finish()
        .await
        .into_iter()
        .map(|request| request.lines().next().unwrap().to_string())
        .collect::<Vec<_>>();
    requests.sort();
    let mut expected = expected
        .iter()
        .map(|path| format!("GET {path} HTTP/1.1"))
        .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(requests, expected);
}

#[tokio::test]
async fn project_listing_preserves_human_display_with_one_request() {
    let expected: Project =
        serde_json::from_value(displayed_project(project(1, "alpha", Some(9)), Value::Null))
            .unwrap();
    let mut server = server(
        serde_json::json!([project(1, "alpha", Some(9))]),
        tasks(),
        clients(),
        1,
    )
    .await;
    let mut output = Vec::new();
    list(server.client(), &["project"], &mut output)
        .await
        .unwrap();
    assert_eq!(String::from_utf8(output).unwrap(), format!("{expected}\n"));
    assert_requests(&mut server, &["/me/projects"]).await;
}

#[tokio::test]
async fn project_listing_json_preserves_full_shape_at_both_flag_positions() {
    for args in [vec!["--json", "project"], vec!["project", "--json"]] {
        let mut server = server(projects(), tasks(), clients(), 2).await;
        let mut output = Vec::new();
        list(server.client(), &args, &mut output).await.unwrap();
        let mut output: Vec<Value> = serde_json::from_slice(&output).unwrap();
        output.sort_by_key(|p| p["id"].as_i64());
        assert_eq!(
            output,
            vec![
                displayed_project(project(1, "alpha", Some(9)), displayed_client()),
                displayed_project(project(2, "beta", None), Value::Null),
            ]
        );
        assert_requests(&mut server, &["/me/projects", "/me/clients"]).await;
    }
}

#[tokio::test]
async fn project_listing_skips_clients_for_empty_unassigned_and_zero_limit_results() {
    for (projects, args, expected_len) in [
        (serde_json::json!([]), vec!["project", "--json"], 0),
        (
            serde_json::json!([project(2, "beta", None)]),
            vec!["project", "--json"],
            1,
        ),
        (projects(), vec!["--number", "0", "project", "--json"], 0),
        (
            serde_json::json!([project(2, "beta", None), project(3, "gamma", None)]),
            vec!["-n", "1", "project", "--json"],
            1,
        ),
    ] {
        let mut server = server(projects, tasks(), clients(), 1).await;
        let mut output = Vec::new();
        list(server.client(), &args, &mut output).await.unwrap();
        let output: Vec<Project> = serde_json::from_slice(&output).unwrap();
        assert_eq!(output.len(), expected_len);
        assert!(output.iter().all(|project| project.client.is_none()));
        assert_requests(&mut server, &["/me/projects"]).await;
    }
}

#[tokio::test]
async fn task_listing_preserves_human_sorting_filtering_and_limits() {
    for (args, expected) in [
        (vec!["task"], "shared @alpha\nshared @alpha\nshared @beta\n"),
        (vec!["task", "--project", "beta"], "shared\n"),
        (vec!["-n", "1", "task"], "shared @alpha\n"),
        (vec!["task", "--project", "absent"], ""),
    ] {
        let mut server = server(projects(), tasks(), clients(), 2).await;
        let mut output = Vec::new();
        list(server.client(), &args, &mut output).await.unwrap();
        assert_eq!(String::from_utf8(output).unwrap(), expected);
        assert_requests(&mut server, &["/me/tasks", "/me/projects"]).await;
    }
}

#[tokio::test]
async fn task_listing_json_preserves_full_shape_order_scope_and_limits() {
    for (args, ids, count) in [
        (vec!["--json", "task"], vec![11, 12, 22], 3),
        (vec!["task", "--json"], vec![11, 12, 22], 3),
        (vec!["--number", "1", "task", "--json"], vec![11], 3),
        (vec!["task", "--json", "--project", "beta"], vec![22], 2),
        (vec!["task", "--json", "--project", "absent"], vec![], 2),
        (vec!["--number", "0", "task", "--json"], vec![], 2),
    ] {
        let mut server = server(projects(), tasks(), clients(), count).await;
        let mut output = Vec::new();
        list(server.client(), &args, &mut output).await.unwrap();
        let output: Vec<Value> = serde_json::from_slice(&output).unwrap();
        let expected = ids.into_iter().map(|id| {
            let project = if id == 22 {
                displayed_project(project(2, "beta", None), Value::Null)
            } else {
                displayed_project(project(1, "alpha", Some(9)), displayed_client())
            };
            serde_json::json!({"id": id, "name": "shared", "workspace_id": 7, "project": project})
        }).collect::<Vec<_>>();
        assert_eq!(output, expected);
        let mut paths = vec!["/me/tasks", "/me/projects"];
        if count == 3 {
            paths.push("/me/clients");
        }
        assert_requests(&mut server, &paths).await;
    }
}

#[tokio::test]
async fn task_listing_empty_and_orphan_results_do_not_fetch_clients() {
    for (projects, tasks, paths) in [
        (projects(), serde_json::json!([]), vec!["/me/tasks"]),
        (
            serde_json::json!([]),
            tasks(),
            vec!["/me/tasks", "/me/projects"],
        ),
    ] {
        for json in [false, true] {
            let mut server = server(projects.clone(), tasks.clone(), clients(), paths.len()).await;
            let mut output = Vec::new();
            let args = if json {
                vec!["task", "--json"]
            } else {
                vec!["task"]
            };
            list(server.client(), &args, &mut output).await.unwrap();
            assert_eq!(output, if json { b"[]\n".as_slice() } else { b"" });
            assert_requests(&mut server, &paths).await;
        }
    }
}

#[tokio::test]
async fn listings_keep_projects_and_tasks_when_clients_are_missing() {
    for (entity, count) in [("project", 2), ("task", 3)] {
        let mut server = server(projects(), tasks(), serde_json::json!([]), count).await;
        let mut output = Vec::new();
        list(server.client(), &[entity, "--json"], &mut output)
            .await
            .unwrap();
        let output: Vec<Value> = serde_json::from_slice(&output).unwrap();
        if entity == "project" {
            assert_eq!(output.len(), 2);
            assert!(output.iter().all(|p| p["client"].is_null()));
        } else {
            assert_eq!(output.len(), 3);
            assert_eq!(output[0]["project"]["id"], 1);
            assert!(output.iter().all(|t| t["project"]["client"].is_null()));
        }
        let mut paths = vec!["/me/projects", "/me/clients"];
        if entity == "task" {
            paths.push("/me/tasks");
        }
        assert_requests(&mut server, &paths).await;
    }
}

#[tokio::test]
async fn listing_fetch_failures_emit_no_partial_output_or_extra_requests() {
    for (entity, failed_path, paths) in [
        ("project", "/me/projects", vec!["/me/projects"]),
        (
            "project",
            "/me/clients",
            vec!["/me/projects", "/me/clients"],
        ),
        ("task", "/me/tasks", vec!["/me/tasks"]),
        ("task", "/me/projects", vec!["/me/tasks", "/me/projects"]),
        (
            "task",
            "/me/clients",
            vec!["/me/tasks", "/me/projects", "/me/clients"],
        ),
    ] {
        for status in [200, 401, 403, 429, 500] {
            let mut server = Server::start(paths.len(), move |request| {
                let path = request.split_whitespace().nth(1).unwrap();
                if path == failed_path {
                    return (status, "unavailable".to_string());
                }
                let body = match path {
                    "/me/projects" => projects(),
                    "/me/tasks" => tasks(),
                    _ => return (500, "unexpected request".to_string()),
                };
                (200, body.to_string())
            })
            .await;
            let mut output = Vec::new();
            assert!(
                list(server.client(), &[entity, "--json"], &mut output)
                    .await
                    .is_err()
            );
            assert!(output.is_empty());
            assert_requests(&mut server, &paths).await;
        }
    }
}

#[tokio::test]
async fn narrow_metadata_reads_retain_unresolved_association_ids() {
    let mut server = server(projects(), tasks(), clients(), 3).await;
    let client = server.client();
    let projects = client.get_projects().await.unwrap();
    assert_eq!(projects[0].client_id, Some(9));
    let tasks = client.get_tasks().await.unwrap();
    assert_eq!(tasks[3].project_id, 99);
    assert_eq!(tasks[3].id, 33);
    let clients = client.get_clients().await.unwrap();
    assert_eq!(clients[0].wid, 7);
    assert_requests(&mut server, &["/me/projects", "/me/tasks", "/me/clients"]).await;
}

#[tokio::test]
async fn time_entry_listings_identify_recurring_work_without_changing_json_or_order() {
    let entries = [
        (
            4_200_000_001,
            "2026-01-02T08:00:00Z",
            "2026-01-02T08:30:00Z",
        ),
        (42, "2026-01-02T10:00:00Z", "2026-01-02T10:30:00Z"),
    ]
    .map(|(id, start, stop)| TimeEntry {
        id,
        description: "Review".into(),
        workspace_id: 7,
        start: start.parse().unwrap(),
        stop: Some(stop.parse().unwrap()),
        duration: 1800,
        billable: true,
        tags: vec!["oss".into()],
        ..TimeEntry::default()
    });
    for (args, requests, limit) in [
        (vec![], 5, 2),
        (vec!["--until", "2026-01-02", "time-entry"], 4, 2),
        (vec!["-v"], 5, 2),
        (vec!["--verbose", "time-entry"], 5, 2),
        (
            vec!["--until", "2026-01-02", "time-entry", "--verbose"],
            4,
            2,
        ),
        (vec!["-n", "1", "time-entry", "-v"], 5, 1),
        (vec!["-n", "1", "time-entry"], 5, 1),
        (vec!["-n", "0"], 5, 0),
        (vec!["--json"], 5, 2),
        (vec!["--json", "time-entry", "--verbose"], 5, 2),
        (
            vec!["-n", "1", "--until", "2026-01-02", "time-entry", "--json"],
            4,
            1,
        ),
    ] {
        let history = serde_json::to_string(&entries.clone().map(NetworkTimeEntry::from)).unwrap();
        let mut server = Server::start(requests, move |request| {
            if request.starts_with("GET /me/time_entries") {
                (200, history.clone())
            } else {
                (200, "[]".to_string())
            }
        })
        .await;
        let mut output = Vec::new();
        list(server.client(), &args, &mut output).await.unwrap();
        server.finish().await;
        let expected = &entries[..limit];
        if args.contains(&"--json") {
            let actual: Value = serde_json::from_slice(&output).unwrap();
            assert_eq!(actual, serde_json::to_value(expected).unwrap());
        } else {
            let text = String::from_utf8(output).unwrap();
            assert_eq!(text.lines().count(), limit);
            for (row, entry) in text.lines().zip(expected) {
                assert!(row.starts_with(&entry.to_string()), "{row}");
                assert!(row.contains('·'), "{row}");
                if args.contains(&"--verbose") || args.contains(&"-v") {
                    assert!(row.contains('→'), "{row}");
                    assert!(row.contains(&format!("ID {}", entry.id)), "{row}");
                } else {
                    assert!(!row.contains('→'), "{row}");
                    assert!(!row.contains("ID "), "{row}");
                }
            }
        }
    }
}

#[tokio::test]
async fn time_entry_listing_uses_paired_dates_or_before() {
    for (args, paths) in [
        (
            vec!["--json"],
            vec![
                "/me/time_entries",
                "/me/projects",
                "/me/tasks",
                "/me/clients",
                "/me/workspaces",
            ],
        ),
        (
            vec!["--json", "--since", "2026-01-02", "--until", "2026-01-05"],
            vec![
                "/me/time_entries?start_date=2026-01-02&end_date=2026-01-04T23%3A59%3A59.999999Z",
                "/me/projects",
                "/me/tasks",
                "/me/clients",
            ],
        ),
        (
            vec!["--until", "2024-02-29", "time-entry", "--json"],
            vec![
                "/me/time_entries?before=2024-02-29T23%3A59%3A59.999999Z",
                "/me/projects",
                "/me/tasks",
                "/me/clients",
            ],
        ),
        (
            vec!["--until", "9999-12-31", "--json"],
            vec![
                "/me/time_entries?before=9999-12-31T23%3A59%3A59.999999Z",
                "/me/projects",
                "/me/tasks",
                "/me/clients",
            ],
        ),
    ] {
        let mut server = Server::start(paths.len(), |_| (200, "[]")).await;
        let mut output = Vec::new();
        list(server.client(), &args, &mut output).await.unwrap();
        assert_eq!(output, b"[]\n");
        assert_requests(&mut server, &paths).await;
    }
}

#[tokio::test]
async fn since_alone_includes_today() {
    let today = || Offset::UTC.to_datetime(Timestamp::now()).date();
    let start = today();
    for since in [start.yesterday().unwrap(), start] {
        let mut server = Server::start(4, |_| (200, "[]")).await;
        let mut output = Vec::new();
        let args = ["--since", &since.to_string(), "--json"];
        list(server.client(), &args, &mut output).await.unwrap();
        assert_eq!(output, b"[]\n");

        // The command can span UTC midnight.
        let expected = [start, today()].map(|day| {
            format!("GET /me/time_entries?start_date={since}&end_date={day}T23%3A59%3A59.999999Z HTTP/1.1")
        });
        let requests = server.finish().await;
        assert!(
            requests.iter().any(|request| {
                let line = request.lines().next().unwrap();
                expected.iter().any(|e| e == line)
            }),
            "{requests:?}"
        );
    }
}

#[tokio::test]
async fn future_since_alone_fails_before_fetching_entries_or_metadata() {
    let mut server = Server::start(0, |_| (200, "[]")).await;
    let mut output = Vec::new();
    let error = list(
        server.client(),
        &["--since", "9999-12-31", "--json"],
        &mut output,
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("--since"), "{error}");
    assert!(output.is_empty());
    server.finish().await;
}

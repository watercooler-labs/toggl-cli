use super::*;
use crate::commands::{delete_project::DeleteProjectCommand, rename_project::RenameProjectCommand};
use colored::Colorize;
use serde_json::json;

#[derive(Clone, Copy)]
enum Mutation {
    Rename,
    Delete,
}

impl Mutation {
    async fn execute(
        self,
        server: &Server,
        name: &str,
        output: &mut Vec<u8>,
    ) -> ResultWithDefaultError<()> {
        match self {
            Self::Rename => {
                RenameProjectCommand::execute_to(
                    server.client(),
                    name.into(),
                    "Renamed".into(),
                    output,
                )
                .await
            }
            Self::Delete => {
                DeleteProjectCommand::execute_to(server.client(), name.into(), output).await
            }
        }
    }

    fn method(self) -> &'static str {
        match self {
            Self::Rename => "PUT",
            Self::Delete => "DELETE",
        }
    }
}

fn project(id: i64, workspace_id: i64, name: &str) -> Value {
    json!({
        "id": id, "workspace_id": workspace_id, "name": name, "client_id": 999,
        "is_private": true, "active": false, "at": "2026-01-02T03:04:05Z",
        "created_at": "2025-01-02T03:04:05Z", "server_deleted_at": null,
        "color": "#123456", "billable": true
    })
}

fn assert_paths(requests: &[String], expected: &[&str]) {
    let lines: Vec<_> = requests
        .iter()
        .map(|request| request.lines().next().unwrap())
        .collect();
    assert_eq!(lines, expected);
}

#[tokio::test]
async fn rename_and_delete_project_fetch_only_projects_and_use_selected_raw_ids() {
    for mutation in [Mutation::Rename, Mutation::Delete] {
        // Preserve exact case, whitespace and unique empty-name lookup semantics.
        for name in ["Target", " Target ", ""] {
            for reverse in [false, true] {
                let mut projects = vec![project(11, 1, "target"), project(42, 73, name)];
                if reverse {
                    projects.reverse();
                }
                let mut server =
                    Server::start(2, move |request| match request.lines().next().unwrap() {
                        "GET /me/projects HTTP/1.1" => (200, json!(projects).to_string()),
                        "PUT /workspaces/73/projects/42 HTTP/1.1" => {
                            (200, project(42, 73, "Renamed").to_string())
                        }
                        "DELETE /workspaces/73/projects/42 HTTP/1.1" => (204, String::new()),
                        _ => (500, "unexpected request".into()),
                    })
                    .await;
                let mut output = Vec::new();
                mutation.execute(&server, name, &mut output).await.unwrap();
                let (message, displayed) = match mutation {
                    Mutation::Rename => ("Project renamed successfully", "Renamed"),
                    Mutation::Delete => ("Project deleted successfully", name),
                };
                let displayed: NetworkProject =
                    serde_json::from_value(project(42, 73, displayed)).unwrap();
                assert_eq!(
                    String::from_utf8(output).unwrap(),
                    format!("{}\n{}\n", message.green(), displayed.into_project(None))
                );
                let requests = server.finish().await;
                assert_paths(
                    &requests,
                    &[
                        "GET /me/projects HTTP/1.1",
                        &format!("{} /workspaces/73/projects/42 HTTP/1.1", mutation.method()),
                    ],
                );
                if matches!(mutation, Mutation::Rename) {
                    let body: Value =
                        serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1)
                            .unwrap();
                    assert_eq!(body, json!({"name": "Renamed"}));
                }
            }
        }
    }
}

#[tokio::test]
async fn rename_and_delete_project_missing_names_do_not_write() {
    for mutation in [Mutation::Rename, Mutation::Delete] {
        for projects in [json!([]), json!([project(42, 73, "Target")])] {
            for name in ["Missing", "", "target", " Target "] {
                let body = projects.to_string();
                let mut server = Server::start(1, move |_| (200, body.clone())).await;
                let mut output = Vec::new();
                mutation.execute(&server, name, &mut output).await.unwrap();
                assert_eq!(
                    String::from_utf8(output).unwrap(),
                    format!(
                        "{}\n",
                        format!("No project found with name '{name}'").yellow()
                    )
                );
                assert_paths(&server.finish().await, &["GET /me/projects HTTP/1.1"]);
            }
        }
    }
}

#[tokio::test]
async fn rename_and_delete_project_reject_ambiguous_names_without_writing() {
    for mutation in [Mutation::Rename, Mutation::Delete] {
        for workspace in [73, 99] {
            for name in ["Target", ""] {
                for reverse in [false, true] {
                    let mut projects = vec![project(42, 73, name), project(43, workspace, name)];
                    if reverse {
                        projects.reverse();
                    }
                    let mut server =
                        Server::start(1, move |_| (200, json!(projects).to_string())).await;
                    let mut output = Vec::new();
                    let error = mutation
                        .execute(&server, name, &mut output)
                        .await
                        .unwrap_err()
                        .to_string();
                    assert!(
                        error.contains(&format!("Ambiguous project name '{name}'")),
                        "{error}"
                    );
                    assert!(error.contains("workspace ID and project ID through the raw API"));
                    assert!(output.is_empty());
                    assert_paths(&server.finish().await, &["GET /me/projects HTTP/1.1"]);
                }
            }
        }
    }
}

#[tokio::test]
async fn rename_and_delete_project_lookup_http_errors_propagate_without_writing() {
    for mutation in [Mutation::Rename, Mutation::Delete] {
        for status in [301, 401, 402, 403, 404, 429, 500, 503] {
            // Even a valid project response must not hide a non-success status.
            let mut server = Server::start(1, move |_| {
                (status, json!([project(42, 73, "Target")]).to_string())
            })
            .await;
            let mut output = Vec::new();
            let error = mutation
                .execute(&server, "Target", &mut output)
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains(&format!("HTTP {status}")), "{error}");
            assert!(output.is_empty());
            assert_paths(&server.finish().await, &["GET /me/projects HTTP/1.1"]);
        }
    }
}

#[tokio::test]
async fn rename_and_delete_project_invalid_lookup_responses_are_not_missing_successes() {
    for mutation in [Mutation::Rename, Mutation::Delete] {
        for (status, body) in [
            (204, ""),
            (200, ""),
            (200, "null"),
            (200, "{}"),
            (200, "[{\"id\":42}]"),
            (200, "not json"),
        ] {
            let mut server = Server::start(1, move |_| (status, body)).await;
            let mut output = Vec::new();
            assert!(
                mutation
                    .execute(&server, "Target", &mut output)
                    .await
                    .is_err()
            );
            assert!(output.is_empty());
            assert_paths(&server.finish().await, &["GET /me/projects HTTP/1.1"]);
        }
    }
}

#[tokio::test]
async fn rename_and_delete_project_mutation_http_errors_propagate() {
    for mutation in [Mutation::Rename, Mutation::Delete] {
        for status in [301, 401, 402, 403, 404, 429, 500, 503] {
            let mut server = Server::start(2, move |request| {
                if request.starts_with("GET /me/projects ") {
                    (200, json!([project(42, 73, "Target")]).to_string())
                } else {
                    (status, project(42, 73, "Renamed").to_string())
                }
            })
            .await;
            let mut output = Vec::new();
            let error = mutation
                .execute(&server, "Target", &mut output)
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains(&format!("HTTP {status}")), "{error}");
            assert!(output.is_empty());
            assert_paths(
                &server.finish().await,
                &[
                    "GET /me/projects HTTP/1.1",
                    &format!("{} /workspaces/73/projects/42 HTTP/1.1", mutation.method()),
                ],
            );
        }
    }
}

#[tokio::test]
async fn rename_project_invalid_mutation_responses_propagate() {
    for (status, body) in [
        (204, ""),
        (200, ""),
        (200, "null"),
        (200, "{}"),
        (200, "not json"),
    ] {
        let mut server = Server::start(2, move |request| {
            if request.starts_with("GET /me/projects ") {
                (200, json!([project(42, 73, "Target")]).to_string())
            } else {
                (status, body.into())
            }
        })
        .await;
        let mut output = Vec::new();
        assert!(
            Mutation::Rename
                .execute(&server, "Target", &mut output)
                .await
                .is_err()
        );
        assert!(output.is_empty());
        assert_paths(
            &server.finish().await,
            &[
                "GET /me/projects HTTP/1.1",
                "PUT /workspaces/73/projects/42 HTTP/1.1",
            ],
        );
    }
}

#[tokio::test]
async fn rename_project_preserves_empty_new_name_request() {
    let mut server = Server::start(2, |request| {
        if request.starts_with("GET /me/projects ") {
            (200, json!([project(42, 73, "Target")]).to_string())
        } else {
            (400, "name cannot be empty".into())
        }
    })
    .await;
    let mut output = Vec::new();
    let error =
        RenameProjectCommand::execute_to(server.client(), "Target".into(), "".into(), &mut output)
            .await
            .unwrap_err()
            .to_string();
    assert!(error.contains("HTTP 400"), "{error}");
    assert!(output.is_empty());
    let requests = server.finish().await;
    assert_paths(
        &requests,
        &[
            "GET /me/projects HTTP/1.1",
            "PUT /workspaces/73/projects/42 HTTP/1.1",
        ],
    );
    let body: Value = serde_json::from_str(requests[1].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body, json!({"name": ""}));
}

use super::*;
use crate::{
    arguments::{Command, CommandLineArguments},
    commands::log::LogCommand,
    config::model::TrackConfig,
};
use clap::Parser;

fn log(args: &[&str]) -> LogCommand {
    let cli = CommandLineArguments::try_parse_from(
        ["toggl", "log"].into_iter().chain(args.iter().copied()),
    )
    .unwrap();
    let Some(Command::Log {
        entry,
        duration,
        start,
    }) = cli.cmd
    else {
        panic!("expected log command")
    };
    let now = "2026-12-12T01:15:50Z".parse().unwrap();
    LogCommand::new(entry, &duration, start.as_deref(), now).unwrap()
}

async fn logged_entry(args: &[&str], config: &str) -> Value {
    let mut server = Server::start(2, |request| {
        let body = match request.lines().next().unwrap() {
            "GET /me?with_related_data=true HTTP/1.1" => {
                let mut data = bootstrap();
                // The project's workspace is not the account default.
                data["default_workspace_id"] = json!(88);
                data
            }
            "POST /time_entries HTTP/1.1" => {
                let mut body = request_body(request);
                body["id"] = json!(42);
                body
            }
            _ => return (500, "unexpected request".to_string()),
        };
        (200, body.to_string())
    })
    .await;
    log(args)
        .execute_with_config(server.client(), |entities| {
            toml::from_str::<TrackConfig>(config)
                .unwrap()
                .get_default_entry(entities)
        })
        .await
        .unwrap();
    let requests = server.finish().await;
    assert_eq!(
        request_lines(&requests),
        [
            "GET /me?with_related_data=true HTTP/1.1",
            "POST /time_entries HTTP/1.1",
        ]
    );
    let body = request_body(&requests[1]);
    assert_eq!(body["created_with"], crate::constants::CLIENT_NAME);
    assert!(body.get("user_id").is_none());
    assert!(body.get("uid").is_none());
    body
}

#[tokio::test]
async fn duration_alone_ends_now_without_reading_or_stopping_a_timer() {
    let body = logged_entry(&["--duration", "30m"], "").await;
    assert_eq!(body["start"], "2026-12-12T00:45:50Z");
    assert_eq!(body["stop"], "2026-12-12T01:15:50Z");
    assert_eq!(body["duration"], 1800);
    assert_eq!(body["workspace_id"], 88);
    assert!(body["project_id"].is_null());
    assert_eq!(body["description"], "");
}

#[tokio::test]
async fn relative_start_is_measured_from_now_and_flags_override_templates() {
    let body = logged_entry(
        &[
            "Reviewing PRs",
            "-d",
            "1h15m",
            "--start",
            "-2h",
            "-p",
            "Project",
            "--task",
            "Task",
            "-b",
            "-t",
            "review",
            "oss",
        ],
        "['*']\ndescription = '{{current_dir}}'\ntags = ['default']",
    )
    .await;
    assert_eq!(body["start"], "2026-12-11T23:15:50Z");
    assert_eq!(body["stop"], "2026-12-12T00:30:50Z");
    assert_eq!(body["duration"], 4500);
    assert_eq!(body["workspace_id"], 1);
    assert_eq!(body["project_id"], 10);
    assert_eq!(body["task_id"], 11);
    assert_eq!(body["description"], "Reviewing PRs");
    assert_eq!(body["tags"], json!(["review", "oss"]));
    assert_eq!(body["billable"], true);
}

#[tokio::test]
async fn absolute_start_uses_utc_and_keeps_directory_defaults() {
    let body = logged_entry(
        &["--duration", "30m", "--start", "2026-12-12T06:15:50+05:30"],
        "['*']\n\
         description = 'Review {{current_dir}}'\n\
         project = 'Project'\n\
         task = 'Task'\n\
         tags = ['oss']\n\
         billable = true",
    )
    .await;
    let dir = std::env::current_dir().unwrap();
    assert_eq!(
        body["description"],
        format!("Review {}", dir.file_name().unwrap().to_string_lossy())
    );
    assert_eq!(body["tags"], json!(["oss"]));
    assert_eq!(body["billable"], true);
    assert_eq!(body["workspace_id"], 1);
    assert_eq!(body["project_id"], 10);
    assert_eq!(body["task_id"], 11);
    assert_eq!(body["start"], "2026-12-12T00:45:50Z");
    assert_eq!(body["stop"], "2026-12-12T01:15:50Z");
    assert_eq!(body["duration"], 1800);
}

#[tokio::test]
async fn configured_workspace_applies_without_a_project() {
    let body = logged_entry(&["-d", "45s"], "['*']\nworkspace = 'Workspace'").await;
    assert_eq!(body["workspace_id"], 1);
    assert_eq!(body["duration"], 45);
}

#[tokio::test]
async fn failed_create_is_reported_without_retrying_the_write() {
    let mut server = Server::start(2, |request| match request.lines().next().unwrap() {
        "GET /me?with_related_data=true HTTP/1.1" => (200, bootstrap().to_string()),
        "POST /time_entries HTTP/1.1" => (503, "unavailable".into()),
        _ => (500, "unexpected request".into()),
    })
    .await;
    let error = log(&["--duration", "30m", "--start", "-30m"])
        .execute_with_config(server.client(), |_| Ok(TimeEntry::default()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("HTTP 503"), "{error}");
    server.finish().await;
}

#[tokio::test]
async fn unsafe_project_selections_never_create_an_entry() {
    for case in ["missing", "duplicate", "conflict"] {
        let mut server = Server::start(1, move |_| {
            let mut data = bootstrap();
            match case {
                "missing" => data["projects"] = json!([]),
                "duplicate" => {
                    let mut duplicate = data["projects"][0].clone();
                    duplicate["id"] = json!(20);
                    data["projects"].as_array_mut().unwrap().push(duplicate);
                }
                _ => data["projects"][0]["workspace_id"] = json!(99),
            }
            (200, data.to_string())
        })
        .await;
        let result = log(&["--duration", "30m", "-p", "Project"])
            .execute_with_config(server.client(), |entities| {
                toml::from_str::<TrackConfig>("['*']\nworkspace = 'Workspace'")
                    .unwrap()
                    .get_default_entry(entities)
            })
            .await;
        assert!(result.is_err(), "{case}");
        assert_eq!(
            request_lines(&server.finish().await),
            ["GET /me?with_related_data=true HTTP/1.1"]
        );
    }
}

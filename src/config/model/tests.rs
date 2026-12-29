use super::*;

#[test]
fn config_tasks_are_scoped_to_the_configured_project() {
    for (project, expected) in [
        (Some("alpha"), Some(11)),
        (Some("beta"), Some(22)),
        (None, None),
    ] {
        let config = TrackConfig {
            default: BranchConfig {
                project: project.map(String::from),
                task: Some("Development".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let entry = config
            .get_default_entry(crate::test_support::entities())
            .unwrap();
        assert_eq!(entry.task.map(|task| task.id), expected);
    }
}

#[test]
fn both_displays_and_new_entries_use_the_selected_block() {
    let settings = BranchConfig {
        description: Some("Selected".into()),
        ..Default::default()
    };
    let config = TrackConfig {
        configs: vec![("^example$".into(), settings)],
        active_index: Some(0),
        ..Default::default()
    };
    let active = config.active_block();
    assert!(config.to_string().contains(&active.to_string()));
    assert!(active.to_string().ends_with(&active.settings.to_string()));
    let entry = config
        .get_default_entry(crate::test_support::entities())
        .unwrap();
    assert_eq!(entry.description, "Selected");
}

#[test]
fn invalid_branch_regex_returns_an_error() {
    let configs = vec![("[".into(), BranchConfig::default())];
    assert!(TrackConfig::matching_index(&configs, Some("main")).is_err());
}

#[test]
fn unknown_optional_config_projects_and_tasks_keep_existing_fallbacks() {
    for (project, task, expected_project) in [
        ("missing", "Development", None),
        ("alpha", "missing", Some(1)),
    ] {
        let config = TrackConfig {
            default: BranchConfig {
                project: Some(project.into()),
                task: Some(task.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let entry = config
            .get_default_entry(crate::test_support::entities())
            .unwrap();
        assert_eq!(entry.project.map(|p| p.id), expected_project);
        assert!(entry.task.is_none());
    }
}

use std::process::Command;

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_toggl"))
}

#[test]
fn subcommands_keep_the_version_flag() {
    let output = binary().args(["start", "--version"]).output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        concat!("toggl-start ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_explains_what_happens_without_arguments() {
    let cases: &[(&[&str], &[&str])] = &[
        (&["--help"], &["Show the running time entry (default)"]),
        (&["help", "list"], &["List time entries (default)"]),
        (&["list", "--help"], &["List time entries (default)"]),
        (
            &["config", "--help"],
            &[
                "With no arguments, show the nearest configuration",
                "mark the active block",
                "-v, --verbose",
            ],
        ),
        (
            &["config", "init", "--help"],
            &[
                "-s, --source <FILE>",
                "TOGGL_CONFIG_TEMPLATE",
                "absolute path",
                "built-in template",
            ],
        ),
        (
            &["config", "list", "--help"],
            &["current source", "-v, --verbose", "--json"],
        ),
        (
            &["config", "active", "--help"],
            &[
                "The default block applies outside Git repositories",
                "-v, --verbose",
            ],
        ),
        (
            &["logout", "--help"],
            &[
                "Without --profile",
                "TOGGL_PROFILE",
                "'default' profile",
                "TOGGL_API_TOKEN",
            ],
        ),
        (
            &["start", "--help"],
            &["configured defaults", "-i for interactive mode"],
        ),
        (
            &["continue", "--help"],
            &[
                "first stopped entry",
                "[ID]",
                "toggl list -v",
                "relative start time",
                "--verbose",
                "requires --interactive",
            ],
        ),
        (&["delete", "--help"], &["toggl list -v"]),
        (
            &["edit", "--help"],
            &["toggl list -v", "running entry", "latest stopped entry"],
        ),
    ];
    for &(args, expected) in cases {
        let output = binary().args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}");
        let help = String::from_utf8(output.stdout).unwrap();
        for phrase in expected {
            assert!(help.contains(phrase), "{args:?} missing {phrase:?}: {help}");
        }
    }
}

#[test]
fn help_groups_project_and_tag_commands_without_advertising_flat_spellings() {
    let help = |args: &[&str]| {
        let output = binary().args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let root = help(&["--help"]);
    let list = help(&["help", "list"]);
    for resource in ["project", "tag"] {
        let group = help(&[resource, "--help"]);
        assert!(root.contains(&format!("\n  {resource} ")));
        assert!(list.contains(&format!("\n  {resource} ")));
        assert!(group.contains(&format!("toggl list {resource}")));
        for action in ["list", "create", "rename", "delete"] {
            assert!(group.contains(&format!("\n  {action} ")), "{group}");
            assert!(!root.contains(&format!("{action}-{resource}")), "{root}");
        }
    }
}

#[test]
fn profile_examples_parse_without_accessing_credentials() {
    for subcommand in ["auth", "logout"] {
        let output = binary()
            .args([subcommand, "--profile", "work", "--help"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

#[test]
fn list_help_explains_time_entry_rows_and_date_filters() {
    for args in [
        &["list", "--help"][..],
        &["list", "time-entry", "--help"],
        &["help", "list", "time-entry"],
        &["list", "help", "time-entry"],
    ] {
        let output = binary().args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}");
        let help = String::from_utf8(output.stdout).unwrap();
        assert!(help.contains("toggl continue <ID>"), "{help}");
        assert!(help.contains("toggl edit <ID>"), "{help}");
        assert!(help.contains("toggl delete <ID>"), "{help}");
        assert!(help.contains("relative start times"), "{help}");
        assert!(help.contains("-v, --verbose"), "{help}");
        assert!(help.contains("local start and stop times"), "{help}");
        assert!(help.contains("only to time entries"), "{help}");
        assert!(help.contains("--until to the following day"), "{help}");
        assert!(
            help.contains("toggl list --since 2026-12-09 --until 2026-12-10 time-entry"),
            "{help}"
        );
    }
}

#[cfg(unix)]
mod isolated_config {
    use super::*;
    use base64::{engine::general_purpose, Engine as _};
    use std::fs;
    use std::path::{Path, PathBuf};

    struct Sandbox {
        _temp: tempfile::TempDir,
        root: PathBuf,
        config_root: PathBuf,
        config: PathBuf,
    }

    fn write_config(root: &Path, directory: &Path, contents: &str) -> PathBuf {
        let encoded = general_purpose::STANDARD.encode(directory.to_str().unwrap());
        let path = root.join(format!("{encoded}.toml"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    impl Sandbox {
        fn new(contents: &str) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let root = temp.path().canonicalize().unwrap();
            #[cfg(target_os = "macos")]
            let config_root =
                root.join("Library/Application Support/studio.watercooler.labs.toggl-cli");
            #[cfg(not(target_os = "macos"))]
            let config_root = root.join(".config/toggl-cli");
            let config = write_config(&config_root, &root, contents);
            Self {
                _temp: temp,
                root,
                config_root,
                config,
            }
        }

        fn command(&self) -> Command {
            let mut command = binary();
            command
                .current_dir(&self.root)
                .env("HOME", &self.root)
                .env("XDG_CONFIG_HOME", self.root.join(".config"))
                .env("XDG_CACHE_HOME", self.root.join(".cache"))
                .env_remove("TOGGL_PROFILE")
                .env_remove("TOGGL_CONFIG_TEMPLATE")
                .env_remove("TOGGL_API_URL")
                .env("TOGGL_API_TOKEN", "dummy-test-token");
            command
        }
    }

    #[test]
    fn invalid_log_arguments_fail_before_loading_templates_or_contacting_toggl() {
        let sandbox = Sandbox::new("['*']\ndescription = '{{$ touch TEMPLATE_RAN}}'\n");
        for (args, expected) in [
            (vec![], "--duration"),
            (vec!["-d", "0s"], "--duration"),
            (vec!["--duration=-30m"], "--duration"),
            (vec!["-d", "1.5s"], "--duration"),
            (vec!["-d", "bad"], "--duration"),
            (vec!["-d", "9223372036854775807s"], "--duration"),
            (vec!["-d", "30m", "--start", "yesterday"], "--start"),
            (vec!["-d", "30m", "--start", "2h"], "--start"),
            (vec!["-d", "30m", "--start", "-15m"], "future"),
            (
                vec!["-d", "30m", "--start", "2099-01-01T00:00:00Z"],
                "future",
            ),
            (vec!["-d", "30m", "--task", "Task"], "--project"),
            (vec!["-d", "30m", "--interactive"], "--interactive"),
        ] {
            let output = sandbox
                .command()
                .args(["--proxy", "http://127.0.0.1:1", "log"])
                .args(&args)
                .output()
                .unwrap();
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(!output.status.success(), "{args:?}");
            assert!(output.stdout.is_empty());
            assert!(stderr.contains(expected), "{args:?}: {stderr}");
            assert!(!sandbox.root.join("TEMPLATE_RAN").exists());
        }
    }

    #[test]
    fn invalid_list_filters_fail_before_profile_resolution() {
        let sandbox = Sandbox::new("invalid = [");
        let check = |args: &[&str], expected: &str| {
            let output = sandbox
                .command()
                .args(["list", "--json"])
                .args(args)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{args:?}");
            assert!(output.stdout.is_empty(), "{args:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(expected), "{args:?}: {stderr}");
        };
        for entity in ["project", "tag", "task", "profile"] {
            check(
                &["--verbose", entity],
                "--verbose is only supported for time entries",
            );
            for flag in ["--since", "--until"] {
                check(
                    &[flag, "2026-12-09", entity],
                    "only supported for time entries",
                );
            }
        }
        check(&["--since", "2026-02-29"], "--since");
        check(&["--until", "not-a-date"], "--until");
        check(
            &["--since", "2026-11-20&injected=1", "--until", "2026-11-21"],
            "--since",
        );
        check(
            &["--since", "2026-12-09", "--until", "2026-12-09"],
            "following day",
        );
        check(
            &[
                "--since",
                "2026-12-09",
                "--until",
                "2026-12-08",
                "time-entry",
            ],
            "--until must be later than --since",
        );
    }

    #[test]
    fn conflicting_cache_flags_are_rejected_across_command_levels() {
        let sandbox = Sandbox::new("invalid = [");
        for args in [
            vec!["--refresh", "current", "--no-cache"],
            vec!["--no-cache", "list", "project", "--refresh"],
        ] {
            let output = sandbox.command().args(args).output().unwrap();
            assert!(!output.status.success());
            assert!(output.stdout.is_empty());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("--refresh") && stderr.contains("--no-cache"),
                "{stderr}"
            );
        }
    }

    #[test]
    fn cache_clear_uses_selected_credentials_without_network_access() {
        let sandbox = Sandbox::new("");
        let output = sandbox
            .command()
            .args(["--proxy", "http://127.0.0.1:1", "cache", "clear"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("Metadata cache cleared"));
        assert!(output.stderr.is_empty());
    }

    #[test]
    fn completions_do_not_read_broken_configuration() {
        let sandbox = Sandbox::new("invalid = [");
        for shell in ["bash", "zsh", "fish", "powershell", "elvish"] {
            let output = sandbox
                .command()
                .args(["completions", "--shell", shell])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(output.stderr.is_empty());
            let script = String::from_utf8(output.stdout).unwrap();
            for resource in ["project", "tag"] {
                for action in ["create", "rename", "delete"] {
                    assert!(script.contains(action), "{shell} missing {action}");
                    let flat = format!("{action}-{resource}");
                    assert!(!script.contains(&flat), "{shell} still suggests {flat}");
                }
            }
        }
    }

    #[test]
    fn config_path_and_delete_can_recover_from_malformed_toml() {
        let sandbox = Sandbox::new("invalid = [");
        let output = sandbox
            .command()
            .args(["config", "--path"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            sandbox.config.to_str().unwrap()
        );
        let output = sandbox
            .command()
            .args(["config", "--delete"])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert!(!sandbox.config.exists());
    }

    #[test]
    fn config_init_registers_a_child_without_replacing_either_configuration() {
        let parent = "['*']\nproject = 'Parent'\n";
        let sandbox = Sandbox::new(parent);
        fs::create_dir_all(sandbox.root.join("child/nested")).unwrap();
        let run = |dir: &str, args: &[&str]| {
            let output = sandbox
                .command()
                .env_remove("CLICOLOR_FORCE")
                .env("VISUAL", "/bin/echo")
                .args(["-C", dir, "config"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let path = |dir: &str| PathBuf::from(run(dir, &["--path"]).trim());
        assert_eq!(path("child"), sandbox.config);
        run("child", &["init"]);
        let child = path("child");
        assert_ne!(child, sandbox.config);
        assert_eq!(
            fs::read_to_string(&child).unwrap(),
            include_str!("../src/config/fixtures/default.toml")
        );

        let customized = "['*']\nproject = 'Child'\n";
        fs::write(&child, customized).unwrap();
        assert!(run("child", &["init"]).contains("already exists"));
        assert_eq!(
            run("child", &["--edit", "init"]).trim(),
            child.to_str().unwrap()
        );
        assert_eq!(path("child/nested"), child);
        assert_eq!(path("."), sandbox.config);
        for args in [&[][..], &["active"]] {
            for (dir, expected) in [
                (".", "Parent"),
                ("child", "Child"),
                ("child/nested", "Child"),
            ] {
                let config: toml::Table = toml::from_str(&run(dir, args)).unwrap();
                assert_eq!(config["*"]["project"].as_str(), Some(expected));
            }
        }
        assert_eq!(fs::read_to_string(&child).unwrap(), customized);
        assert_eq!(fs::read_to_string(&sandbox.config).unwrap(), parent);
    }

    #[test]
    fn config_init_copies_the_source_verbatim_without_evaluating_it() {
        let sandbox = Sandbox::new("invalid = [");
        let source = sandbox.root.join("work defaults.toml");
        let template = "# Keep this comment and the line endings\r\n\
                        ['*']\r\ndescription = '{{$ touch TEMPLATE_RAN}}'\r\n\
                        project = '{{git_root}}'\r\n\
                        ['^work/']\r\nproject = '{{base_dir}}'";
        let default = sandbox.root.join("default.toml");
        fs::write(&default, "['*']\nproject = 'Default'\n").unwrap();
        for (dir, flag, file, env) in [
            ("first", "--source", source.as_path(), default.as_path()),
            (
                "second",
                "-s",
                Path::new("../work defaults.toml"),
                Path::new("relative.toml"),
            ),
        ] {
            let child = sandbox.root.join(dir);
            fs::create_dir(&child).unwrap();
            fs::write(&source, template).unwrap();
            let output = sandbox
                .command()
                .env("TOGGL_CONFIG_TEMPLATE", env)
                .args(["-C", dir, "config", "init", flag])
                .arg(file)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(output.stderr.is_empty());
            assert!(!child.join("TEMPLATE_RAN").exists());
            assert_eq!(fs::read_to_string(&source).unwrap(), template);
            fs::write(&source, "changed = true").unwrap();

            let output = sandbox
                .command()
                .args(["-C", dir, "config", "--path"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            let path = String::from_utf8(output.stdout).unwrap();
            assert_eq!(fs::read_to_string(path.trim()).unwrap(), template);
        }
        assert_eq!(fs::read_to_string(&sandbox.config).unwrap(), "invalid = [");
    }

    #[test]
    fn config_init_uses_the_environment_template_unless_empty() {
        let sandbox = Sandbox::new("");
        let source = sandbox.root.join("work defaults.toml");
        let template = "# Work\n['*']\ndescription = '{{$ touch TEMPLATE_RAN}}'\n";
        fs::write(&source, template).unwrap();
        for (value, expected) in [
            (source.as_path(), template),
            (
                Path::new(""),
                include_str!("../src/config/fixtures/default.toml"),
            ),
        ] {
            fs::remove_file(&sandbox.config).unwrap();
            let output = sandbox
                .command()
                .env("TOGGL_CONFIG_TEMPLATE", value)
                .args(["config", "init"])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert_eq!(fs::read_to_string(&sandbox.config).unwrap(), expected);
            assert!(!sandbox.root.join("TEMPLATE_RAN").exists());
        }
    }

    #[test]
    fn config_init_skips_the_source_for_an_existing_registration() {
        let sandbox = Sandbox::new("['*']\nproject = 'Existing'\n");
        let original = fs::read(&sandbox.config).unwrap();
        for args in [&[][..], &["--source", "missing.toml"]] {
            let output = sandbox
                .command()
                .env("TOGGL_CONFIG_TEMPLATE", "relative.toml")
                .args(["config", "init"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(String::from_utf8_lossy(&output.stdout).contains("already exists"));
            assert_eq!(fs::read(&sandbox.config).unwrap(), original);
        }
    }

    #[test]
    fn config_init_rejects_unreadable_or_invalid_sources_before_creating_a_file() {
        let sandbox = Sandbox::new("");
        fs::remove_dir_all(&sandbox.config_root).unwrap();
        let default = sandbox.root.join("default.toml");
        fs::write(&default, "['*']\n").unwrap();
        fs::write(sandbox.root.join("broken.toml"), "['*']\ntags = [").unwrap();
        fs::create_dir(sandbox.root.join("directory")).unwrap();
        for (source, reason) in [
            ("missing.toml", "cannot read"),
            ("directory", "cannot read"),
            ("broken.toml", "invalid TOML"),
        ] {
            let output = sandbox
                .command()
                .env("TOGGL_CONFIG_TEMPLATE", &default)
                .args(["config", "init", "--source", source])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            assert!(output.stdout.is_empty());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains(source) && stderr.contains(reason),
                "{stderr}"
            );
            assert!(!sandbox.config_root.exists());
        }
    }

    #[test]
    fn config_init_reports_bad_environment_templates_instead_of_falling_back() {
        let sandbox = Sandbox::new("");
        fs::remove_file(&sandbox.config).unwrap();
        fs::write(sandbox.root.join("local.toml"), "['*']\n").unwrap();
        fs::write(sandbox.root.join("broken.toml"), "tags = [").unwrap();
        for (path, reason) in [
            (PathBuf::from("local.toml"), "absolute path"),
            (sandbox.root.join("missing.toml"), "cannot read"),
            (sandbox.root.join("broken.toml"), "invalid TOML"),
        ] {
            let output = sandbox
                .command()
                .env("TOGGL_CONFIG_TEMPLATE", &path)
                .args(["config", "init"])
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            assert!(output.stdout.is_empty());
            let stderr = String::from_utf8_lossy(&output.stderr);
            for detail in ["TOGGL_CONFIG_TEMPLATE", path.to_str().unwrap(), reason] {
                assert!(stderr.contains(detail), "{stderr}");
            }
            assert!(!sandbox.config.exists());
        }
    }

    #[test]
    fn config_list_marks_only_the_nearest_source_without_evaluating_templates() {
        use std::os::unix::fs::PermissionsExt;

        let sandbox = Sandbox::new("invalid = [");
        let work = sandbox.root.join("work");
        let src = work.join("web/src");
        fs::create_dir_all(&src).unwrap();
        let file = write_config(
            &sandbox.config_root,
            &work,
            "['*']\ndescription = '{{$ touch TEMPLATE_RAN}}'\n",
        );
        let git = sandbox.root.join("git");
        fs::write(&git, "#!/bin/sh\ntouch GIT_RAN\n").unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
        let run = |args: &[&str]| {
            let output = sandbox
                .command()
                .env("PATH", format!("{}:/bin:/usr/bin", sandbox.root.display()))
                .env_remove("CLICOLOR_FORCE")
                .args(["-C", "work/web/src", "config"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            assert!(!src.join("TEMPLATE_RAN").exists());
            assert!(!src.join("GIT_RAN").exists());
            output
        };
        let plain = run(&["list"]);
        assert!(plain.stderr.is_empty());
        let root = sandbox.root.display();
        let source = work.display();
        assert_eq!(
            plain.stdout,
            format!("  {root}\n* {source}  # current source\n").as_bytes()
        );
        for args in [["list", "-v"], ["--verbose", "list"]] {
            let verbose = run(&args);
            assert_eq!(
                verbose.stderr,
                format!("# Configuration inherited from {source}\n\n").as_bytes()
            );
            let expected = format!(
                "  {root}\n    {}\n\n* {source}  # current source\n    {}\n",
                sandbox.config.display(),
                file.display()
            );
            assert_eq!(verbose.stdout, expected.as_bytes());
        }
        let json = run(&["list", "--json"]);
        assert!(json.stderr.is_empty());
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&json.stdout).unwrap(),
            serde_json::json!([
                {"directory": sandbox.root, "config_path": sandbox.config, "current": false},
                {"directory": work, "config_path": file, "current": true},
            ])
        );
    }

    #[test]
    fn config_list_can_identify_a_broken_local_configuration() {
        let sandbox = Sandbox::new("invalid = [");
        let output = sandbox
            .command()
            .args(["config", "list", "--verbose", "--json"])
            .env("CLICOLOR_FORCE", "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            output.stderr,
            format!("# Configuration defined for {}\n\n", sandbox.root.display()).as_bytes()
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
            serde_json::json!([
                {"directory": sandbox.root, "config_path": sandbox.config, "current": true},
            ])
        );
    }

    #[test]
    fn config_list_decodes_nested_orphaned_paths_and_skips_bad_names() {
        let sandbox = Sandbox::new("");
        fs::remove_file(&sandbox.config).unwrap();
        let root = &sandbox.config_root;
        // The first '?' ends a Base64 group with '/'; the second adds another level.
        let expected = ["/a", "/a?", "/a?bc?d"].map(|directory| {
            let file = write_config(root, Path::new(directory), "invalid = [");
            serde_json::json!({"directory": directory, "config_path": file, "current": false})
        });
        for name in [
            "bad!.toml",
            "cmVsYXRpdmU=.toml",
            "profiles.json",
            "notes.toml.bak",
        ] {
            fs::write(root.join(name), "").unwrap();
        }
        std::os::unix::fs::symlink(root, root.join("loop")).unwrap();
        let output = sandbox
            .command()
            .env("CLICOLOR_FORCE", "1")
            .args(["config", "list", "--json", "--verbose"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap(),
            serde_json::json!(expected)
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(stderr.lines().count(), 2, "{stderr}");
        assert!(stderr.contains("bad!.toml"));
        assert!(stderr.contains("cmVsYXRpdmU=.toml"));
    }

    #[test]
    fn config_list_handles_a_missing_config_directory_without_creating_it() {
        let sandbox = Sandbox::new("");
        fs::remove_dir_all(&sandbox.config_root).unwrap();
        for json in [false, true] {
            let mut command = sandbox.command();
            command.args(["config", "list"]);
            if json {
                command.arg("--json");
            }
            let output = command.output().unwrap();
            assert!(output.status.success());
            assert!(output.stderr.is_empty());
            if json {
                assert_eq!(output.stdout, b"[]\n");
            } else {
                assert!(String::from_utf8_lossy(&output.stdout).contains("toggl config init"));
            }
            assert!(!sandbox.config_root.exists());
        }
    }

    #[test]
    fn verbose_config_distinguishes_local_and_inherited_configuration_on_stderr() {
        let sandbox = Sandbox::new("['*']\nproject = 'Example'\n[main]\n");
        std::fs::create_dir_all(sandbox.root.join("child/nested")).unwrap();
        let run = |dir: &str, args: &[&str]| {
            let output = sandbox
                .command()
                .args(["-C", dir, "config"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{args:?}: {output:?}");
            output
        };
        for (dir, source) in [(".", "defined for"), ("child/nested", "inherited from")] {
            let expected = format!("# Configuration {source} {}\n\n", sandbox.root.display());
            for args in [&[][..], &["active"][..], &["--path"][..]] {
                let plain = run(dir, args);
                assert!(plain.stderr.is_empty());
                for flag in ["-v", "--verbose"] {
                    let verbose = run(dir, &[args, &[flag]].concat());
                    assert_eq!(verbose.stdout, plain.stdout);
                    assert_eq!(verbose.stderr, expected.as_bytes());
                }
            }
            assert_eq!(run(dir, &["-v", "active"]).stderr, expected.as_bytes());
        }
    }

    #[test]
    fn config_views_mark_the_same_block_and_round_trip_as_toml() {
        // Identical settings and overlapping filters must still yield one active header.
        let contents = r#"
['*']
billable = false
['^feature/']
billable = false
['^\w+/']
billable = false
['^feature/fix$']
billable = false
[main]
workspace = "default"
description = "A \"quoted\" title\nwith another line"
project = "Example"
tags = ["one, two", '#three']
billable = true
["^dev's/\\d+.*"]
task = "  Development  "
profile = "work"
billable = true
"#;
        let sandbox = Sandbox::new(contents);
        let expected: toml::Table = toml::from_str(contents).unwrap();
        let run = |args: &[&str]| {
            let output = sandbox
                .command()
                .env_remove("CLICOLOR_FORCE")
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        let check = |pattern: &str, header: &str| {
            let all = run(&["config"]);
            let active = run(&["config", "active"]);
            assert_eq!(all.matches("# active").count(), 1, "{all}");
            assert_eq!(active.lines().next(), Some(header));
            assert!(all.contains(&active), "{all}");
            assert!(active.contains("# workspace = \"default\"\n"));
            assert!(active.contains("# profile = \"default\"\n"));
            if pattern != "*" {
                assert!(all.starts_with("['*'] # default\n"), "{all}");
            }
            let listed: toml::Table = toml::from_str(&all).unwrap();
            assert_eq!(listed, expected);
            assert!(listed.keys().eq(expected.keys()), "{all}");
            let selected: toml::Table = toml::from_str(&active).unwrap();
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[pattern], expected[pattern]);
        };

        check("*", "['*'] # active (default)");
        let init = Command::new("git")
            .current_dir(&sandbox.root)
            .args(["init", "-q", "-b", "feature/fix"])
            .status()
            .unwrap();
        assert!(init.success());
        check("^feature/", "['^feature/'] # active");
    }

    #[test]
    fn config_colors_preserve_the_plain_output() {
        let sandbox = Sandbox::new("['*']\nprofile = 'work'\n[main]\nworkspace = 'Team'\n");
        let ansi = regex::Regex::new(r"\x1b\[[0-9;]*m").unwrap();
        for args in [
            &["config"][..],
            &["config", "active"],
            &["config", "list", "-v"],
        ] {
            let run = |force| {
                let output = sandbox
                    .command()
                    .args(args)
                    .env("CLICOLOR_FORCE", force)
                    .output()
                    .unwrap();
                assert!(output.status.success());
                String::from_utf8(output.stdout).unwrap()
            };
            let plain = run("0");
            let colored = run("1");
            assert!(!ansi.is_match(&plain));
            assert!(ansi.is_match(&colored));
            assert_eq!(ansi.replace_all(&colored, ""), plain);
        }
    }

    #[test]
    fn malformed_config_is_an_error_not_a_panic() {
        let sandbox = Sandbox::new("invalid = [");
        let output = sandbox.command().args(["config"]).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("panicked"));
    }

    #[test]
    fn profile_resolution_never_expands_unrelated_templates() {
        let sandbox = Sandbox::new("['*']\ndescription = '{{$ touch TEMPLATE_RAN}}'\n");
        // An invalid API path is rejected locally, with no request or keyring access.
        let output = sandbox
            .command()
            .args(["api", "invalid-path"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("invalid API path"));
        assert!(output.stdout.is_empty());
        assert!(!sandbox.root.join("TEMPLATE_RAN").exists());
    }

    #[test]
    fn network_errors_exit_nonzero_without_emitting_json() {
        let sandbox = Sandbox::new("");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = format!("http://{}", listener.local_addr().unwrap());
        drop(listener);
        for args in [
            vec!["list", "--json"],
            vec!["list", "--json", "--since", "2026-11-20"],
            vec!["api", "/me"],
        ] {
            let output = sandbox
                .command()
                .args(["--proxy", &proxy])
                .args(args)
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1));
            assert!(
                output.stdout.is_empty(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            assert!(!output.stderr.is_empty());
        }
    }

    #[test]
    fn invalid_templates_do_not_pollute_stdout() {
        let sandbox = Sandbox::new("['*']\ndescription = '{{unknown_macro}}'\n");
        let output = sandbox.command().args(["config"]).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("Unrecognized macro"));
    }

    #[test]
    fn requests_go_to_the_selected_server() {
        use std::io::{Read, Write};
        let sandbox = Sandbox::new("");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            (0..2)
                .map(|_| {
                    let (mut socket, _) = listener.accept().unwrap();
                    let mut bytes = Vec::new();
                    let mut chunk = [0; 1024];
                    while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                        let read = socket.read(&mut chunk).unwrap();
                        assert_ne!(read, 0);
                        bytes.extend_from_slice(&chunk[..read]);
                    }
                    socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                        )
                        .unwrap();
                    String::from_utf8(bytes).unwrap()
                })
                .collect::<Vec<_>>()
        });
        let reports = format!("{origin}/reports/api/v3/shared");
        for path in ["/me", reports.as_str()] {
            let output = sandbox
                .command()
                .env("NO_PROXY", "127.0.0.1")
                .env("TOGGL_API_URL", format!("{origin}/api/v9/"))
                .args(["api", path])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("GET /api/v9/me HTTP/1.1"));
        assert!(requests[1].starts_with("GET /reports/api/v3/shared HTTP/1.1"));
        for request in requests {
            let request = request.to_lowercase();
            assert!(request.contains(concat!(
                "user-agent: toggl-cli/",
                env!("CARGO_PKG_VERSION"),
                "\r\n"
            )));
            assert!(request.contains("authorization: basic "));
        }
    }

    #[test]
    fn invalid_servers_fail_only_for_commands_that_use_one() {
        let sandbox = Sandbox::new("['*']\ndescription = 'Work'\n");
        for (args, succeeds) in [
            (vec!["list"], false),
            (vec!["auth", "token"], false),
            (vec!["logout"], false),
            (vec!["config"], true),
            (vec!["completions", "--shell", "bash"], true),
        ] {
            let output = sandbox
                .command()
                .env("TOGGL_API_URL", "track.example.com/api/v9")
                .args(&args)
                .output()
                .unwrap();
            assert_eq!(output.status.success(), succeeds, "{args:?}");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert_eq!(stderr.contains("TOGGL_API_URL"), !succeeds, "{stderr}");
        }
    }
}

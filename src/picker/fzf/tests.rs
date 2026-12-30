use super::*;
use crate::models::{Project, TimeEntry};
use crate::picker::PickableItemKind;
use crate::time_entry_rows::TimeEntryRows;

fn time_entry(id: i64, description: &str, tags: &[&str]) -> PickableItem {
    PickableItem::from_time_entry(
        &TimeEntry {
            id,
            description: description.into(),
            tags: tags.iter().map(|tag| (*tag).into()).collect(),
            start: "2026-01-01T12:00:00Z".parse().unwrap(),
            stop: Some("2026-01-01T12:30:00Z".parse().unwrap()),
            duration: 1800,
            ..TimeEntry::default()
        },
        &TimeEntryRows::new(false, false),
    )
}

fn project(id: i64, name: &str) -> PickableItem {
    PickableItem::from_project(Project {
        id,
        name: name.into(),
        ..Project::default()
    })
}

#[test]
fn time_entry_shows_duration_and_relative_start_without_the_id() {
    let items = [time_entry(42, "smoke unique-name", &[])];
    assert!(
        items[0]
            .formatted
            .starts_with("[0:30:00]  –  smoke unique-name")
    );
    assert!(items[0].formatted.contains('·'));
    assert!(!items[0].formatted.contains("ID "));
    let input = format_as_fzf_input(&items).unwrap();
    assert_eq!(input, format!("0\t{}\0", items[0].formatted));
    let selected = selection_from_output(Some(0), input.as_bytes(), &items).unwrap();
    assert_eq!(selected.id, 42);
    assert!(matches!(selected.kind, PickableItemKind::TimeEntry));
}

#[test]
fn from_time_entry_with_tags_and_description_whitespace_round_trips() {
    let items = [time_entry(43, " \tfirst\nsecond  ", &["one", "two"])];
    assert!(items[0].formatted.contains("\tfirst second"));
    assert!(items[0].formatted.contains("[one, two]"));
    assert!(!items[0].formatted.contains('\n'));
    let input = format_as_fzf_input(&items).unwrap();
    let selected = selection_from_output(Some(0), input.as_bytes(), &items).unwrap();
    assert_eq!(selected.id, 43);
}

#[test]
fn identical_time_entry_rows_keep_distinct_ids() {
    let items = [time_entry(41, "Review", &[]), time_entry(42, "Review", &[])];
    assert_eq!(items[0].formatted, items[1].formatted);
    let input = format_as_fzf_input(&items).unwrap();
    let second = input.split_inclusive('\0').nth(1).unwrap();
    let selected = selection_from_output(Some(0), second.as_bytes(), &items).unwrap();
    assert_eq!(selected.id, 42);
}

#[test]
fn duplicate_labels_select_their_own_keys() {
    let items = [project(10, "same"), project(20, "same")];
    assert_eq!(items[0].formatted, items[1].formatted);
    let input = format_as_fzf_input(&items).unwrap();
    assert_eq!(input, "0\tsame\x001\tsame\0");
    for (record, expected_id) in input.split_inclusive('\0').zip([10, 20]) {
        let selected = selection_from_output(Some(0), record.as_bytes(), &items).unwrap();
        assert_eq!(selected.id, expected_id);
        assert!(matches!(selected.kind, PickableItemKind::Project));
    }
}

#[test]
fn selection_rejects_malformed_unknown_multiple_and_non_utf8_output() {
    let items = [project(10, "same")];
    for output in [
        &b""[..],
        b"\0",
        b"same\0",
        b"0\tsame",
        b"0\tsame\n",
        b"\tsame\0",
        b"-1\tsame\0",
        b"+0\tsame\0",
        b"x\tsame\0",
        b"1\tsame\0",
        b"9999999999999999999999999999999999999999\tsame\0",
        b"0\tsame\x000\tsame\0",
        b"0\tsame\0\0",
        b"0\t\xff\0",
    ] {
        assert!(
            matches!(
                selection_from_output(Some(0), output, &items),
                Err(PickerError::Generic)
            ),
            "accepted malformed output: {output:?}"
        );
    }
    assert!(matches!(
        selection_from_output(Some(0), b"0\tsame\0", &[]),
        Err(PickerError::Generic)
    ));
}

#[test]
fn selection_uses_ordinal_when_fzf_strips_ansi_from_label() {
    let items = [project(10, "\x1b[31msame\x1b[0m")];
    let selected = selection_from_output(Some(0), b"0\tsame\0", &items).unwrap();
    assert_eq!(selected.id, 10);
}

#[test]
fn nul_in_label_is_rejected_instead_of_injecting_a_record() {
    let items = [time_entry(42, "smoke\0another row", &[])];
    assert!(matches!(
        format_as_fzf_input(&items),
        Err(PickerError::Generic)
    ));
}

#[test]
fn selection_distinguishes_cancellation_from_failure() {
    for status in [Some(130), Some(128), Some(254), None] {
        assert!(matches!(
            selection_from_output(status, b"\xff", &[]),
            Err(PickerError::Cancelled)
        ));
    }
    for status in [Some(1), Some(2), Some(127), Some(255)] {
        assert!(matches!(
            selection_from_output(status, b"", &[]),
            Err(PickerError::Generic)
        ));
    }
}

#[test]
fn fzf_searches_the_entire_label_not_the_hidden_ordinal() {
    let command = fzf_command();
    let args: Vec<_> = command
        .get_args()
        .map(|arg| arg.to_str().unwrap())
        .collect();
    assert_eq!(
        args,
        [
            "--delimiter=\t",
            "--with-nth=2..",
            "--read0",
            "--print0",
            "--no-multi",
            "--ansi",
        ]
    );
    // Unlike -n2.. with the default whitespace delimiter, the only omitted
    // field is our ordinal, not the first word of the description/project.
    for item in [time_entry(42, "smoke", &[]), project(10, "smoke")] {
        let input = format_as_fzf_input(&[item]).unwrap();
        assert!(input.split_once('\t').unwrap().1.contains("smoke"));
    }
}

#[test]
fn missing_fzf_returns_not_installed() {
    let directory = tempfile::tempdir().unwrap();
    let mut command = Command::new(directory.path().join("missing-fzf"));
    assert!(matches!(
        pick_with_command(&mut command, &[project(10, "smoke")]),
        Err(PickerError::FzfNotInstalled)
    ));
}

#[cfg(unix)]
#[test]
fn subprocess_round_trip_closes_stdin_and_preserves_formatted_selection() {
    let items = [time_entry(42, "smoke", &[])];
    let selected = pick_with_command(Command::new("sh").args(["-c", "cat"]), &items).unwrap();
    assert_eq!(selected.id, 42);
}

#[cfg(unix)]
#[test]
fn subprocess_early_exit_does_not_panic_on_broken_pipe() {
    let items = [time_entry(42, &"x".repeat(2 * 1024 * 1024), &[])];
    for (script, cancelled) in [
        ("exec 0<&-; exit 130", true),
        ("exec 0<&-; printf '0\\tlabel\\0'; exit 0", false),
    ] {
        let result = pick_with_command(Command::new("sh").args(["-c", script]), &items);
        let error = result.err().expect("early exit must fail");
        assert!(matches!(
            (error, cancelled),
            (PickerError::Cancelled, true) | (PickerError::Generic, false)
        ));
    }
}

#[test]
#[ignore = "opt-in: requires fzf on PATH; uses --filter without a terminal or API access"]
fn real_fzf_matches_first_words_and_round_trips_selection() {
    for item in [
        time_entry(42, "smoke", &[]),
        time_entry(43, "smoke unique-name", &["tag"]),
        time_entry(44, "smoke\n\t spaced  ", &[]),
        project(45, "smoke"),
        project(46, "smoke project  "),
        project(47, "\x1b[31msmoke\x1b[0m"),
    ] {
        let expected = item.key.to_string();
        let mut command = fzf_command();
        command
            .env_remove("FZF_DEFAULT_OPTS")
            .env_remove("FZF_DEFAULT_OPTS_FILE")
            .arg("--filter=smoke");
        let selected = pick_with_command(&mut command, &[item]).unwrap();
        assert_eq!(selected.to_string(), expected);
    }

    // Filter mode can return multiple rows even with --no-multi. Reject them
    // rather than silently choosing one of two indistinguishable labels.
    for (items, filter) in [
        (vec![project(10, "smoke"), project(20, "smoke")], "smoke"),
        (vec![project(10, "smoke")], "0"),
    ] {
        let mut command = fzf_command();
        command
            .env_remove("FZF_DEFAULT_OPTS")
            .env_remove("FZF_DEFAULT_OPTS_FILE")
            .arg(format!("--filter={filter}"));
        assert!(matches!(
            pick_with_command(&mut command, &items),
            Err(PickerError::Generic)
        ));
    }
}

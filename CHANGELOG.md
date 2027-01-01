# Changelog

## Unreleased

### Added

- Set `TOGGL_API_URL` to use an alternate Toggl host or a Toggl-compatible API
  server. Tokens, profiles and cached metadata are kept separate for each
  server. See [Toggl-compatible servers](README.md#toggl-compatible-servers)
  for the server requirements.
- Requests now identify themselves as `toggl-cli/<version>`.

### Fixed

- `toggl list --since` and `--until` no longer include an entry that starts at
  exactly midnight UTC after the last day in the range.

## 0.7.1 — 2026-12-29

### Added

- `toggl continue <ID>` resumes a stopped entry even after it drops out of
  recent history. Copy the ID from `toggl list -v`. A missing or already
  running entry leaves the current timer untouched
  ([#137](https://github.com/watercooler-labs/toggl-cli/issues/137)).
- `toggl config list` shows all configured directories and marks the one
  in use without running templates. Add `-v` for file paths or `--json`
  for scripts ([#135](https://github.com/watercooler-labs/toggl-cli/issues/135)).
- `toggl config init --source FILE` copies a TOML template without expanding
  macros. Set `TOGGL_CONFIG_TEMPLATE` to an absolute path to reuse a template
  by default. Only use trusted templates: previewing or using a configuration
  can run shell commands even in inactive blocks. See the
  [configuration guide](src/config/README.md)
  ([#133](https://github.com/watercooler-labs/toggl-cli/issues/133),
  [#134](https://github.com/watercooler-labs/toggl-cli/issues/134)).

### Fixed

- When branch patterns overlap, the **first match in file order** now wins
  for both time entry defaults and profile selection. Put specific patterns
  before broader ones and check the result with `toggl config active`.
- `toggl config init` can now give a subdirectory its own configuration
  without changing the parent's file or overwriting an existing local file.

### Compatibility and packaging

- `toggl config` and `toggl config active` now print resolved TOML instead
  of `key: value` lines. Both mark the active block; `active` shows only that
  block. Add `-v` to see the source directory on stderr
  ([#138](https://github.com/watercooler-labs/toggl-cli/issues/138)).
- Stable GitHub releases now trigger crates.io Trusted Publishing and, for
  the latest release, a tested update to the [Homebrew tap](https://github.com/watercooler-labs/homebrew-pkg).
  Install with `brew install watercooler-labs/pkg/toggl-cli`
  ([#131](https://github.com/watercooler-labs/toggl-cli/pull/131),
  [#132](https://github.com/watercooler-labs/toggl-cli/pull/132)).

## 0.7.0 — 2026-12-26

### Added

- Record completed work without interrupting a running timer:
  `toggl log "Code review" -d 30m`. By default the entry ends now. Use
  `--start` with a negative offset or an RFC 3339 timestamp to log earlier work
  ([#125](https://github.com/watercooler-labs/toggl-cli/pull/125)).
- `toggl list` and `toggl continue -i` show relative start times. Use
  `toggl list -v` or `toggl continue -iv` for local start and stop times and
  the IDs accepted by `edit` and `delete`. Both pickers distinguish entries
  with identical labels ([#128](https://github.com/watercooler-labs/toggl-cli/pull/128)).
- `toggl project` and `toggl tag` group `create`, `rename`, `delete` and `list`.
  `toggl list project` and `toggl list tag` remain supported, as do all six
  original commands such as `create-project`. Regenerate shell completions
  to see the grouped commands ([#129](https://github.com/watercooler-labs/toggl-cli/pull/129)).

### Fixed

- `toggl list --since DATE` now includes entries through today (UTC), and
  `--until DATE` alone includes the named day. With both flags, the end date
  remains **exclusive**. For one day, set `--until` to the following day.
  Empty or reversed ranges and date filters on other resources now fail
  instead of returning misleading results
  ([#124](https://github.com/watercooler-labs/toggl-cli/pull/124),
  [#127](https://github.com/watercooler-labs/toggl-cli/pull/127)).
- Help now explains command defaults, including which entry `edit` selects
  and which profile `logout` uses ([#126](https://github.com/watercooler-labs/toggl-cli/pull/126)).
- Editing without an ID preserves ownership and project/task associations
  even when cached display metadata is missing.

### Compatibility and API usage

- Scripts that parse human-readable listings should use `toggl list --json`.
  The JSON format and UTC timestamps are unchanged.
- The CLI now caches account metadata on disk for up to 24 hours. Project,
  task, client and tag names, workspace details and profile information are
  stored in plaintext, **not** API tokens or time entries. Use `--refresh`
  after external changes, `--cache-ttl` to set the maximum age in seconds,
  `--no-cache` to bypass the cache or `toggl cache clear` to remove metadata
  for the selected account ([#112](https://github.com/watercooler-labs/toggl-cli/issues/112)).
- Requests are paced at up to one per second per token on this machine.
  The CLI remembers server cooldowns across invocations, reports when to try
  again and never automatically retries a failed write. Clearing metadata
  does not reset quota limits ([#110](https://github.com/watercooler-labs/toggl-cli/issues/110)).

## 0.6.1 — 2026-12-08

- Reduced API requests for timer operations, project and task listings,
  and project changes. `edit ID` and `delete ID` fetch the requested entry
  directly, including entries outside recent history. Edits preserve the
  entry's owner. Project rename and delete reject ambiguous names rather
  than selecting an arbitrary workspace
  ([#113](https://github.com/watercooler-labs/toggl-cli/pull/113)).
- Fixed `fzf` selection for duplicate labels and whitespace, and preserved
  the existing credential identities when updating native keyring backends.

## 0.6.0 — 2026-11-21

### Added

- Named API-token profiles for multiple accounts, with CLI, environment and
  per-directory/branch configuration selection; `list profile` supports JSON
  ([#101](https://github.com/watercooler-labs/toggl-cli/pull/101)).
- Raw `toggl api` access with HTTP methods, JSON files/stdin and typed fields
  ([#102](https://github.com/watercooler-labs/toggl-cli/pull/102)). Treat raw output
  as sensitive: `/me` includes the API token.
- Shell-completion generation for Bash, Zsh, Fish, PowerShell and Elvish
  ([#100](https://github.com/watercooler-labs/toggl-cli/pull/100)).
- `list task`, optional project filtering, and project-scoped task selection
  ([#98](https://github.com/watercooler-labs/toggl-cli/pull/98)).
- Source-build support for FreeBSD and other XDG Unix platforms
  ([#99](https://github.com/watercooler-labs/toggl-cli/pull/99)), with a FreeBSD
  CI job. Use an environment token where no persistent keyring is available.

### Fixed

- `--profile` now works before or after subcommands, including `auth` and `logout`.
  Existing default credentials retain the same keyring identity.
- Explicit CLI/environment profiles no longer parse unrelated config templates.
  Completion generation and config recovery work with malformed TOML; parse
  errors return a normal failure instead of panicking or polluting stdout.
- HTTP errors no longer masquerade as successful empty lists. Network/status
  failures propagate to stderr and a nonzero exit code; all requests have a
  timeout. Missing project references in task data no longer panic.
- Invalid project/task selections, config failures and cancelled interactive
  selections do not stop the running timer. Continue selects stopped entries
  without assuming the running entry is first or requiring a post-create refetch.
- Release preparation respects minor/explicit versions, checks subprocess
  failures and restores files on failure. Drafts are gated on complete builds
  and artifact smoke tests instead of being replaced on every push.

### Compatibility and packaging

- Source builds now require **Rust 1.100.0**; the repository pins that compiler.
- `start --task` requires `--project`; tasks are resolved within that project.
  A CLI project override does not retain a task from a different configured project.
- Scripts must now handle nonzero exit codes for network/API failures rather
  than interpreting an outage as an empty dataset.
- Credential precedence is CLI profile > `TOGGL_PROFILE` > config profile >
  `TOGGL_API_TOKEN` > default keyring. Named profiles override an environment token.
- Windows archives use `x86_64-pc-windows-msvc` instead of the GNU target and
  statically link the C runtime. A versioned Scoop manifest is included.
- Archives include completion scripts and the license, with per-target checksum
  files. See [the runbook](docs/releasing.md) for platform runtime requirements.
- Dependencies and the lockfile were refreshed. Known informational maintenance
  warnings and the atty Windows allocator assessment are documented in
  [SECURITY.md](SECURITY.md).

### Release validation

Automated checks, manual smoke checks and package-manager verification are
documented in [docs/releasing.md](docs/releasing.md).

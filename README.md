# toggl-cli

Unofficial CLI for [Toggl Track](https://toggl.com/track/) written in Rust, using the [v9 API](https://developers.track.toggl.com/docs/).

## Usage

Building from source requires **Rust 1.100.0 or newer**. The repository pins
1.100.0 via `rust-toolchain.toml` so rustup selects the tested compiler.

```shell
cargo build --locked # or cargo build --locked --release
```

On Debian/Ubuntu, install `build-essential pkg-config libssl-dev`
first. FreeBSD source builds require `pkgconf openssl dbus`; use `TOGGL_API_TOKEN`
there rather than relying on a persistent native keyring.

Installing the binary.

### From [crates.io](https://crates.io/crates/toggl)

```shell
cargo install --locked toggl
```

### Homebrew

```sh
brew install watercooler-labs/pkg/toggl-cli
```

If Homebrew asks for trust, review the [formula](https://github.com/watercooler-labs/homebrew-pkg/blob/main/Formula/toggl-cli.rb)
then run `brew trust --formula watercooler-labs/pkg/toggl-cli` and retry.
The [tap](https://github.com/watercooler-labs/homebrew-pkg) installs the native
Apple Silicon or Intel archive on macOS. Linux and `--HEAD` installs build
from source. To upgrade, run `brew update` then `brew upgrade toggl-cli`.

### Prebuilt binaries and Windows Scoop

Download the archive for your platform from [GitHub releases](https://github.com/watercooler-labs/toggl-cli/releases).
Each archive includes the binary, license and completion scripts, with a
matching `<target>.sha256` checksum file. Verify the checksum before installing.

Starting with 0.6.0, Windows archives use the native **MSVC** target rather than
GNU. A generated Scoop manifest is attached to each release:

```powershell
scoop install https://github.com/watercooler-labs/toggl-cli/releases/latest/download/toggl-cli.json
```

See the [release runbook](docs/releasing.md) for build-platform and runtime checks.

### From Arch Linux aur
[![toggl-cli](https://img.shields.io/aur/version/toggl-cli?label=toggl-cli)](https://aur.archlinux.org/packages/toggl-cli/)
[![toggl-cli-bin](https://img.shields.io/aur/version/toggl-cli-bin?label=toggl-cli-bin)](https://aur.archlinux.org/packages/toggl-cli-bin/)

toggl-cli is available on the [AUR](https://wiki.archlinux.org/index.php/Arch_User_Repository):
- [toggl-cli](https://aur.archlinux.org/packages/toggl-cli/) (release package)
- [toggl-cli-bin](https://aur.archlinux.org/packages/toggl-cli-bin/) (binary release package)

You can install it using your [AUR helper](https://wiki.archlinux.org/index.php/AUR_helpers) of choice.

Example:
```shell
$ yay -Sy toggl-cli
```

### From source

```shell
cargo install --locked --path .
```

> This places the release optimized binary at `~/.cargo/bin/toggl`. Make sure to add `~/.cargo/bin` to your `$PATH` so that you can run the binary from any directory.

You can invoke the binary using the `toggl` command now. Alternatively you can also run the command directly using `cargo run`

```shell
cargo run [command]


# To list the first 3 time entries returned by Toggl
cargo run list -n 3
```

The first command you need to run is `auth` to set up your [Toggl API token](https://support.toggl.com/en/articles/3116844-where-is-my-api-token-located).

```shell
cargo run auth [API_TOKEN] # or toggl auth [API_TOKEN]
```

The CLI stores the API token in your operating system's keychain using [keyring-core](https://crates.io/crates/keyring-core) and its native credential stores.

> **Note**: On some linux environments the `keyring` store is not persistent
> across reboots. We recommend exporting the api token as `TOGGL_API_TOKEN`
> in your shell profile. The CLI will use this environment variable if it is
> set. You don't need to run the `auth` command if you have the environment
> variable set.

### Log a completed time entry

Use `toggl log` to record time you've already spent. It doesn't prompt or
stop a running timer. Without `--start`, the entry ends now.

```shell
# Log the last 30 minutes
toggl log "Reviewing PRs" --duration 30m -p "OSS Product"

# Start two hours ago and finish 45 minutes ago
toggl log "Planning" -d 1h15m --start -2h

# Use an exact start time with a UTC offset or Z
toggl log "Code review" -d 30m --start 2026-12-12T00:45:50Z -t review oss
```

`--duration` must be positive. Use whole seconds for durations and negative
start offsets. An explicit start can also be an RFC3339 timestamp. The entry
must end at or before the current time.

Like `toggl start`, `log` uses directory and branch templates from `toggl config`
and accepts a description, `--project`, `--task`, `--tags`, and `--billable`.
The project determines the workspace. Without a project, `log` uses the
configured workspace or your account default. Ambiguous project names and
projects outside the configured workspace are rejected before creating an entry.

### Inspect directory configuration

Run `toggl config init` to give the current directory its own configuration,
even if it inherits one from a parent. This leaves the parent's file untouched.
Running `init` again won't overwrite your changes.

To use [your own template](src/config/README.md#start-from-your-own-template)
by default, set `TOGGL_CONFIG_TEMPLATE` to its absolute path. Override it for
one directory with `toggl config init --source ~/templates/work.toml`.

Use `toggl config --edit` to set defaults for `toggl start` and `toggl log`.
The [configuration guide](src/config/README.md) explains branch rules and
[template macros](src/config/README.md#macros), including the difference
between `{{base_dir}}` and `{{current_dir}}`.

`toggl config` shows the nearest configuration as resolved TOML and marks the
active block. `toggl config active` shows only that block. Add `-v` or `--verbose`
to see whether the configuration is defined for the current directory or
inherited from a parent. This note goes to stderr, leaving stdout unchanged.
Use `toggl config --path` to find the stored TOML file.

`toggl config list` shows only directories with their own configuration.
A star marks the current source. For example, from `/work/web/src`:

```text
$ toggl config list
  /personal
* /work  # current source
  /work/api
```

Use `toggl config list -v` to see each file path below its directory and the
source note on stderr. Listing uses filenames only: it never runs templates,
and it still shows configurations for directories you've moved or deleted.

`toggl config list --json` returns an array with absolute `directory` and
`config_path` values and a `current` boolean. To print just the directories:

```shell
toggl config list --json | jq -r '.[].directory'
```

### List time entries

`toggl list` and `toggl list time-entry` show each entry's duration, description
and how long ago it started. Entries stay in the order returned by Toggl.
Use `-n` to limit the number shown.

```text
$ toggl list -n 2
[0:30:00]  –  Review @OSS  ·  2 hours ago
[1:30:00]  –  Review @OSS  ·  yesterday
```

Use `-v` or `--verbose` to see local start and stop times and the ID to pass to
`toggl continue <ID>`, `toggl edit <ID>` or `toggl delete <ID>`. Entries that
cross midnight show both dates. Active timers show `running` in place of the
stop time.

```text
$ toggl list -n 2 -v
[0:30:00]  –  Review @OSS  ·  2026-12-24 08:00 → 08:30  ID 4200000001
[1:30:00]  –  Review @OSS  ·  2026-12-23 23:00 → 2026-12-24 00:30  ID 4200000000
```

### List time entries by date

`--since` and `--until` filter time entries by their start date (`YYYY-MM-DD`).
Use either flag alone or both together, before the optional `time-entry`
subcommand. Other lists (projects, tasks, tags and profiles) reject date filters.

```shell
toggl list --since 2026-12-12                     # Dec 12 through today (UTC)
toggl list --until 2026-12-09                     # Latest entries through Dec 9
toggl list --since 2026-12-09 --until 2026-12-10  # Dec 9 only
```

Used alone, `--until` includes the named day. With both flags, the range starts
on `--since` and stops **before** `--until`, so `--until` must be later than
`--since`. For a single day, use the following day as the end date. Use `--json`
for machine-readable `start` and `stop` timestamps in UTC:

```shell
toggl list --since 2026-12-09 --until 2026-12-10 time-entry --json
```

### Continue a time entry

`toggl continue` resumes the first stopped entry in your history. To resume a
specific entry, copy its ID from `toggl list -v`. You can reuse a saved ID even
after the entry drops out of recent history.

```shell
toggl continue 4200000001   # Resume Review @OSS by ID
toggl continue -i           # Choose from recent entries
toggl continue -iv          # Show exact times and IDs in the picker
```

Continuing stops the current timer and starts a new one with the selected
entry's description, workspace, project, task, tags and billable status. If the
ID is missing from Toggl or belongs to a running entry, nothing changes.

Use `-i` (`--interactive`) instead of an ID to pick from the same rows as
`toggl list`. Add `-v` (`--verbose`) to distinguish repeated entries by their
local start and stop times and IDs. Cancelling the picker leaves the running
timer untouched.

### Projects and tags

Use `toggl list project` or `toggl list tag` to see available names. The
`project` and `tag` commands also offer `list` alongside `create`, `rename`
and `delete`:

```shell
toggl list -n 5 project --json     # Same as: toggl project list -n 5 --json
toggl list tag                     # Same as: toggl tag list

toggl project create "Website" --color '#06aaf5'
toggl project rename "Website" "Website redesign"
toggl tag create review
toggl tag rename review "code review"
```

New projects and all tag commands use your default workspace. Project rename
and delete look for an exact, unique name across workspaces. To delete by
name, use `toggl project delete <NAME>` or `toggl tag delete <NAME>`.

Existing scripts can keep using `create-project`, `rename-project`,
`delete-project`, `create-tag`, `rename-tag` and `delete-tag`.

### API requests

Project/task lists fetch only the metadata needed for their output, not time-entry
history. Given an ID, `continue`, `edit` and `delete` fetch the entry directly
without searching recent history. They also fetch project/task metadata as needed.

Project rename and delete each use one `GET /me/projects` lookup and one mutation;
missing or ambiguous names cause no mutation. These name lookups remain fresh even
when metadata caching is enabled. Implicit time-entry edits select the running entry
(or latest stopped entry) from fresh history, then use the same direct-edit path.

Project rename/delete names match exactly and case-sensitively. If multiple projects
share a name (even across workspaces), the command now rejects the ambiguous lookup
rather than choosing an arbitrary project. Use a specific workspace ID and project ID
through `toggl api` for these cases.

### Metadata caching and rate limits

Projects, tasks, clients, workspaces, tags, and a token-free user profile are cached
on disk for **up to 24 hours** by default, shared across CLI invocations. Each resource
gets an independent expiry adjustment of 0–20% earlier (19.2–24 hours by default),
sampled when stored and persisted so reads never move its expiry. This spreads out
refreshes without exceeding the configured maximum age. Refreshes are on demand,
not scheduled; process locks coalesce concurrent refreshes for the same account.
A timer's bundled `/me?with_related_data=true` lookup also populates the individual
metadata caches.
Time-entry history, current timers, authentication checks, and `toggl api` responses
are **never cached**. Cached profile emails are not proof that a token is still valid.

```shell
toggl list project --refresh       # Fetch fresh metadata and replace cached data
toggl current --no-cache           # Bypass metadata reads and fills
toggl list task --cache-ttl 900     # Accept metadata up to 15 minutes old
toggl cache clear --profile work   # Clear this account's metadata; no API request
```

These flags work before or after subcommands. `--refresh` refreshes each needed
resource once per invocation; it cannot be combined with `--no-cache`.
`--cache-ttl` sets the maximum age; the same 0–20% early-expiry jitter applies to
custom values. `--cache-ttl 0` disables caching. Refresh/clear do not reset server
cooldowns.

Project/tag writes invalidate affected metadata; time-entry writes invalidate tag
metadata because they can create tags. Unknown raw API writes invalidate all account
metadata (Reports API POST queries do not). Invalidation still happens with
`--no-cache` and after uncertain write failures. Logout clears the account's metadata.
Explicit project/task name or entry-ID metadata misses refresh cached data once
before proceeding or reporting an error. Use `--refresh` to pick up external renames
or changes to configuration defaults immediately; otherwise metadata can remain
stale until its TTL expires. Expired data is not silently served on API errors.

The cache lives under the OS user cache directory, in `metadata-v1/`:

- Linux: `$XDG_CACHE_HOME/toggl-cli` (usually `~/.cache/toggl-cli`)
- macOS: `~/Library/Caches/studio.watercooler.labs.toggl-cli`
- Windows: the `toggl-cli` project's cache directory under `%LOCALAPPDATA%`

Accounts are isolated by API base URL and a SHA-256 fingerprint of the effective
token, not the profile name. Profiles using the same token share a cache; replacing
a token selects a new cache namespace. Files contain metadata in plaintext, but
**never API tokens or time-entry history**. Unix cache directories/files are created
with `0700`/`0600` permissions. Refreshes and mutations use process locks and atomic
file replacement. Corrupt or unavailable metadata storage falls back to API reads.

Requests are conservatively paced at no more than one per second per token on
this machine, following Toggl's burst-limit guidance; this is separate from the
hourly quota. Pacing state is shared when storage is available. Quota exhaustion
(HTTP 402 with quota information) and burst limiting (HTTP 429) report reset/retry
times. Known cooldowns are persisted so later invocations fail promptly without
repeating the request. `Retry-After` supports both seconds and HTTP dates; a 429
without a usable value backs off for three minutes. Confirmed quota exhaustion
without either reset or retry timing uses a conservative one-hour cooldown.

Quota errors identified by their body are remembered even if quota headers are
missing. A successful response reporting zero remaining requests also starts a
cooldown. When quota and burst limits overlap, the longest applicable delay wins;
reset times come from the server, not the next clock-hour boundary. Ordinary
subscription-related 402 errors are not treated as quota exhaustion. Requests,
especially writes, are **not automatically retried**.

Toggl's [quota documentation](https://engineering.toggl.com/docs/track/#api-quota)
describes a sliding-window quota per user and organization, plus a separate user
bucket for `/me` requests. Workspaces in the same organization share one cooldown,
including workspace-specific Reports API requests. The CLI learns organization IDs
from workspace metadata and the bundled bootstrap, including warm-cache reads,
without additional API probes. The ID mapping persists alongside cooldown state.

If a workspace's organization is unknown, active organization cooldowns hold
potentially related workspace/organization requests conservatively; user-scoped
reads remain available to obtain metadata. Known unrelated organizations remain
usable once scopes can be resolved. An unrecognized raw endpoint is treated as
potentially sharing any quota rather than silently assuming the user bucket.
The CLI uses response headers rather than spending requests to poll quota endpoints.
Caching reduces requests, but does not bypass those limits: even one fresh `current`
request per minute exceeds a 30-request/hour allowance. Avoid frequent status polling.

### Profiles

If you have multiple Toggl accounts (e.g. work and personal), you can
store separate tokens under named profiles.

```shell
toggl auth --profile work
toggl auth --profile personal
```

Select a profile in three ways (listed in priority order):

1. **CLI flag**: applies to a single command:
   ```shell
   toggl --profile work start
   toggl --profile personal list
   ```

2. **Environment variable**: applies to all commands in the session:
   ```shell
   export TOGGL_PROFILE=work
   toggl start
   ```

3. **TOML config**: applies per-directory/branch via your auto-tracking
   config:
   ```toml
   ['*']
   profile = "work"
   project = "{{current_dir}}"
   ```

If no profile is specified, the CLI uses the `default` profile, which is
fully backwards compatible with existing setups.

**Priority order:**
1. Explicit `--profile` flag → always uses keyring (ignores `TOGGL_API_TOKEN`)
2. `TOGGL_PROFILE` environment variable → uses keyring for that profile
3. `profile` field in TOML config → uses keyring for that profile
4. `TOGGL_API_TOKEN` environment variable → uses the token directly (no keyring)
5. Keyring `default` profile → fallback

`TOGGL_API_TOKEN` is used only when **none** of `--profile`, `TOGGL_PROFILE`,
or a TOML `profile` selects a stored credential. An explicit CLI or environment
profile skips config-based profile lookup. The `--profile` flag works before or
after a subcommand, including `auth` and `logout`.

For example, with no environment or config profile selected:

```shell
export TOGGL_API_TOKEN=xxx  # Used by default
toggl start                  # Uses TOGGL_API_TOKEN
toggl --profile work start   # Uses keyring "work" profile (ignores env var)
```

To clear a specific profile's stored token:

```shell
toggl logout --profile work
```

To list all stored profiles and their associated email addresses:

```shell
$ toggl list profile
  default    user@example.com
* work       user@company.com  (active)
  personal   user@personal.com
```

The `*` marker indicates the currently active profile based on your
`--profile` flag, `TOGGL_PROFILE` environment variable, or TOML config.
The `default` profile is always listed, even if it was never registered
with `toggl auth --profile`.

For scripting, pass `--json` to get machine-readable output:

```shell
$ toggl list profile --json
[
  {
    "name": "default",
    "email": "user@example.com",
    "active": false
  },
  {
    "name": "work",
    "email": "user@company.com",
    "active": true
  }
]
```

Note: `toggl list profile` ignores the `-n` limit.

### Toggl-compatible servers

Set `TOGGL_API_URL` to use an alternate Toggl host or another server that
implements the Toggl Track API. Include the `/api/v9` path:

```shell
export TOGGL_API_URL=https://track.example.com/api/v9
toggl auth
toggl list
```

- Saved tokens, profiles and cached metadata are separate for each server, so
  a token saved for Toggl is never sent to another one. `TOGGL_API_TOKEN` is
  sent to whichever server is selected.
- `toggl api` also accepts absolute URLs on the selected server, for example
  its reports API. When that server is Toggl, any `https://` host under
  `toggl.com` works.
- `http://` works for servers on a trusted network, but your API token and
  data are sent **unencrypted**. Use `https://` everywhere else.
- Unset the variable to go back to Toggl.

The CLI makes the same requests as it does to Toggl. The server must support
`GET /me?with_related_data=true` and `POST /time_entries`. Without them,
listing entries can still work, but commands such as `start`, `log` and
`continue` fail.

### Shell completions

The `completions` command prints a completion script for `bash`, `zsh`,
`fish`, `powershell` or `elvish` to stdout.

```shell
# bash
toggl completions --shell bash > ~/.local/share/bash-completion/completions/toggl

# zsh, any directory in your $fpath
toggl completions --shell zsh > ~/.zfunc/_toggl

# fish
toggl completions --shell fish > ~/.config/fish/completions/toggl.fish
```

### Commands

Run the `help` command to see a list of available commands.

```shell
$ toggl help
Track time with Toggl. Without a command, show the running time entry.

Usage: toggl [OPTIONS] [COMMAND]

Commands:
  cache        Manage metadata cached for the selected account
  current      Show the running time entry (default)
  list         List time entries unless another resource is specified
  running      Show the running time entry (same as 'current')
  stop         Stop the running time entry
  api          Issue a raw request against the Toggl API and print the JSON response
  auth         Authenticate with the Toggl API. Find your API token at https://track.toggl.com/profile#api-token
  logout       Clear the selected profile's stored token and cached metadata
  start        Start a time entry using configured defaults (use -i for interactive mode)
  log          Log a completed time entry without interrupting the running timer
  continue     Resume a time entry by ID (default: the first stopped entry in your history)
  project      List, create, rename or delete projects
  tag          List, create, rename or delete tags in the default workspace
  edit         Edit a time entry (without edit flags, open $VISUAL, $EDITOR, or vim)
  delete       Delete a time entry by ID
  config       Show or manage the auto-tracking configuration for this directory
  completions  Create tab-completion scripts
  help         Print this message or the help of the given subcommand(s)

Options:
  -C <DIRECTORY>               Change directory before running the command
      --proxy <PROXY>          Use custom proxy
      --fzf                    Use fzf instead of the default picker
      --profile <PROFILE>      Profile name for API token (e.g. 'work', 'personal')
      --refresh                Refresh metadata once per resource during this invocation
      --no-cache               Bypass metadata cache reads and fills (writes still invalidate old data)
      --cache-ttl <CACHE_TTL>  Maximum metadata age in seconds; expires up to 20% earlier; 0 disables caching [default: 86400]
  -h, --help                   Print help
  -V, --version                Print version

```

You can also run the `help` command on a specific subcommand.

```shell
$ toggl help start
Start a time entry using configured defaults (use -i for interactive mode)

Usage: toggl start [OPTIONS] [DESCRIPTION]

Arguments:
  [DESCRIPTION]  Description of the time entry

Options:
  -i, --interactive            Prompt for project or task selection and billable status as needed
  -p, --project <PROJECT>      Exact name of the project you want the time entry to be associated with
  -t, --tags [<TAGS>...]       Space separated list of tags to associate with the time entry, e.g. 'tag1 tag2 tag3'
      --task <TASK>            Exact name of the task you want the time entry to be associated with, requires --project
  -b, --billable               Mark the time entry as billable
      --profile <PROFILE>      Profile name for API token (e.g. 'work', 'personal')
      --refresh                Refresh metadata once per resource during this invocation
      --no-cache               Bypass metadata cache reads and fills (writes still invalidate old data)
      --cache-ttl <CACHE_TTL>  Maximum metadata age in seconds; expires up to 20% earlier; 0 disables caching [default: 86400]
  -h, --help                   Print help
  -V, --version                Print version

```

### Raw API access

For debugging and exploration, the `api` command issues a raw request
against the Toggl API using your stored credentials and prints the JSON
response. The response is printed untouched, so you can inspect fields that
the CLI's model layer does not surface (for example `duronly` or `at` on a
time entry), or check the live schema before adding a new endpoint to the
client.

```shell
# The currently running time entry, exactly as the API returns it
$ toggl api /me/time_entries/current

# Compose with jq for ad-hoc queries
$ toggl api /me/projects | jq '.[].name'

# Error responses include the HTTP status and the response body
$ toggl api /nonexistent/endpoint
HTTP 404 Not Found: 404 page not found
```

The `api` command follows Unix conventions: exit code 0 on success and 1
on failure, JSON data on stdout, and errors on stderr. Any non-2xx HTTP
status is a failure, so stdout never mixes success data with error
bodies.

By default the request is a GET against the
[v9 API](https://engineering.toggl.com/docs/api/time_entries). Pass an
absolute URL to reach other APIs on `api.track.toggl.com`, or on the
[server you selected](#toggl-compatible-servers), such as the
[reports API](https://engineering.toggl.com/docs/reports/):

```shell
# A detailed report via the v3 reports API
toggl api \
  https://api.track.toggl.com/reports/api/v3/workspace/{wid}/search/time_entries \
  -X POST -f start_date=2026-11-19 -f end_date=2026-11-20
```

Write requests are supported with `-X`, `-i` (raw JSON body from a file,
or `-` for stdin) and two repeatable `key=value` flags:

- `-f` / `--raw-field` sends the value as a string, always
- `-F` / `--field` parses the value as a typed parameter: booleans,
  integers and floats are sent as such, anything else as a string. Use
  `@<path>` or `@-` to read the value from a file or stdin

Empty responses (e.g. HTTP 204 from a `DELETE`) print nothing:

```shell
# Create a tag
$ toggl api /workspaces/{wid}/tags -X POST -f name=inbox

# Numeric and boolean fields
$ toggl api /workspaces/{wid}/projects -X POST \
  -F name="new project" -F billable=true -F rate=5500

# Send a body from stdin
$ echo '{"start_date": "2026-11-19"}' \
  | toggl api \
    https://api.track.toggl.com/reports/api/v3/workspace/{wid}/search/time_entries \
    -X POST -i -
```

Replace `{wid}` with your workspace ID (see `toggl api /me/workspaces`).

> **Note**: because the response is printed untouched, it can contain
> secrets. For example `toggl api /me` includes your API token. Pipe
> carefully, e.g. `toggl api /me | jq 'del(.api_token)'` when sharing
> output.

Some useful paths:

```shell
toggl api /me                         # your user profile
toggl api /me/time_entries            # time entries
toggl api /me/time_entries/current    # the running entry
toggl api /me/projects                # your projects
toggl api /me/workspaces              # your workspaces
```

## Testing

To run the unit-tests

```shell
cargo test --locked --all-targets
```

Tests use mock credentials and local HTTP servers, never a live Toggl account.
The isolated native-keyring round-trip is opt-in; see the
[release checklist](docs/releasing.md#manual-smoke-checks).

## Linting

Common lint tools

```shell
cargo fmt # Formatting the code to a unified style.

cargo clippy --fix # To automatically fix common mistakes.
```

The CI will also run the lint commands for all pull-requests.
See [pull_request.yml](.github/workflows/pull_request.yml) for more details.

## Releasing

Follow [docs/releasing.md](docs/releasing.md) for the complete checklist,
manual smoke tests, publishing steps and package-manager verification.

From a clean checkout, `./pkg/autodoc minor` prepares a minor release (no
argument means a patch release). It updates `Cargo.toml`, `Cargo.lock` and this
README using the pinned stable compiler. Use `--commit` to commit those files,
`--refresh` to regenerate help without bumping, or `--check` to check for drift.

Releases are **not** published automatically on push. Dispatch **Draft Release**
for the intended commit after merging the version and release notes. It gates
the draft on CI and native artifact smoke checks. Publishing a stable GitHub
release authorizes **Publish Release Metadata** to verify the archives and
publish the matching commit to crates.io using [Trusted Publishing](docs/releasing.md#cratesio-trusted-publishing).
The workflow also refreshes the Scoop manifest and requests a tested Homebrew
update for the latest stable release. Manual metadata runs never publish a crate.

See [CHANGELOG.md](CHANGELOG.md) for user-facing changes and
[SECURITY.md](SECURITY.md) for the dependency audit policy.

---

Built by the [Watercooler Studio](https://watercooler.studio/)

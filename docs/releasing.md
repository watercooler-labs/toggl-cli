# Release runbook

Release preparation is local and reversible. **Publishing a stable GitHub
release also authorizes publication to crates.io.** Configure [Trusted
Publishing](#cratesio-trusted-publishing) and the [Homebrew tap](#homebrew-tap)
before the first automated release. Never use production time entries for smoke
tests. Do not publish while any gate below is failing or unverified.

## Supported build matrix

| Artifact | Build / native smoke runner |
| --- | --- |
| `aarch64-apple-darwin` | `macos-latest` (macOS 26 ARM64) |
| `x86_64-apple-darwin` | `macos-26-intel` (native Intel; `macos-latest` is ARM64) |
| `x86_64-unknown-linux-gnu` | `ubuntu-latest` (Ubuntu 26.04 x86-64) |
| `x86_64-pc-windows-msvc` | `windows-latest` (Windows Server 2025 x86-64), static C runtime |

FreeBSD 15.1 has a source-build/test job, not a prebuilt release artifact.
FreeBSD users should use `TOGGL_API_TOKEN`; persistent keyring behavior is not
promised there. On Linux, the existing kernel-keyring backend may not survive a
reboot. Do not silently switch backends during a dependency upgrade.

Check the runner image in the build log for each release: `-latest` labels move.
Linux binaries dynamically link system libraries, including OpenSSL, and depend
on the build runner's glibc (Ubuntu 26.04 ships glibc 2.43). Users of older
distributions should build from source. macOS binaries are smoke-tested on
macOS 26; compatibility with older macOS versions needs a
separate check before being advertised. The Windows target changed from GNU to
MSVC in 0.6.0; update scripts that construct artifact names.

## Prepare a version

1. Start from a clean, up-to-date checkout of the intended release branch.
2. Use `./pkg/autodoc minor`, `./pkg/autodoc patch`, or an explicit version such
   as `./pkg/autodoc 0.6.0`. `--commit` can appear before or after the version.
   The helper uses pinned stable Rust, not nightly. It stops on command failure,
   restores version/docs files if preparation fails, and only stages the three
   release files when asked to commit.
3. Update `CHANGELOG.md`, noting compatibility changes, migration instructions,
   contributor PRs and any operational limitations. Review `SECURITY.md` against
   the latest audit rather than copying an old assessment.
4. Commit the version, lockfile, help snapshots and release notes with an
   emoji-prefixed imperative subject, e.g. `🚢 Prepare release 0.6.0`.

For docs-only changes, use `./pkg/autodoc --refresh`; CI checks drift with
`./pkg/autodoc --check`. Do not bump the version just to refresh help.

## Automated gates

Run from the committed checkout:

```sh
rustc --version                         # 1.100.0
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo audit --deny warnings
rustfmt --edition 2021 --check pkg/autodoc.rs
rustc --edition=2021 --test pkg/autodoc.rs -o target/autodoc-tests
target/autodoc-tests
python3 -m unittest discover -s pkg -p 'test_*.py'
shellcheck pkg/autodoc
./pkg/autodoc --check
cargo publish --dry-run --locked
```

Python tooling requires Python 3.11+. Workflow syntax is checked by
`go run github.com/rhysd/actionlint/cmd/actionlint@v1.7.12`.

The normal test suite uses mock keyrings and loopback HTTP servers. It must not
require secrets, a logged-in Toggl account, or an unlocked desktop keyring.
The lockfile must pass the RustSec audit without warnings; see `SECURITY.md`.

## Create and inspect the draft

After pushing/merging the preparation commit (a separate maintainer action):

```sh
gh workflow run draft_release.yml --ref main
gh run list --workflow draft_release.yml
```

Confirm the workflow's `headSha` is the intended commit. The workflow runs CI,
builds all four native targets with `--locked`, and executes `--version`, help,
profile parsing and all completion generators from the **extracted archives**.
Only then does it create `v<version>` as a draft, with its target pinned to that
commit. It does not delete unrelated drafts or publish automatically. Reruns
can replace assets only on a draft for the same commit; a published release or
existing tag must never be overwritten.

A complete draft contains four ZIPs, four `<target>.sha256` files, `VERSION`, and
an installable `toggl-cli.json` Scoop manifest. Archives contain only the binary,
license and completion scripts. Download and verify before proceeding:

```sh
gh release download v0.6.0 --dir dist --clobber
python3 pkg/release.py verify --tag v0.6.0
```

The verifier requires all targets, matching versions and matching hashes. Inspect
generated GitHub notes and incorporate the curated changelog. Older `-next`
drafts are not release candidates for this process; remove obsolete drafts only
after confirming they are no longer needed.

## Manual smoke checks

Record the OS/version, artifact checksum, tested commit and result for each item.
A green cross-compile is not a native runtime check.

- [ ] Run the opt-in isolated keyring test in an unlocked native session on
  macOS, Windows and Linux:
  `cargo test --locked --test keyring -- --ignored --test-threads=1`.
  It uses a unique `togglcli-release-smoke` identity and a dummy value, never
  existing tokens, and cleans up its own credential.
- [ ] On Linux, macOS and Windows in disposable OS accounts, authenticate a
  **test Toggl account** with the previous release (default and named profiles).
  Verify the new binary can read both without reauthenticating, then log out.
- [ ] Authenticate two named test profiles, list profiles in text/JSON, check
  `--profile` before/after commands, and log out. Verify CLI > environment profile
  > config profile > environment token > default keyring precedence.
- [ ] In a disposable Toggl workspace, start/current/stop/continue a timer. Test
  duplicate task names across projects, `list task --project`, config overrides,
  editor-based edit, tags/projects, and cleanup. A misspelled project/task or
  cancelled picker must leave the existing timer running.
- [ ] Exercise `api` GET, a reversible write, empty DELETE responses, invalid
  authentication and rate-limit/error handling. Never record unredacted `/me`
  output: it includes the token.
- [ ] Load the generated completions in supported shells, not just generate them.
- [ ] Install the downloaded Windows manifest with Scoop, and test `toggl.exe`
  on a clean machine without a compiler toolchain installed.
- [ ] Confirm FreeBSD CI passes and smoke-test environment-token authentication
  if advertising FreeBSD runtime support in the release notes.

These gates are intentionally not marked complete by source-only tests. Real
account access and interactive/native environments require a maintainer.

## Publish the reviewed commit

Only after all gates and release notes are reviewed:

1. Verify the draft still targets the tested full commit SHA and its assets
   match. Publish the draft from the GitHub UI as a release maintainer. For a
   stable release use `vMAJOR.MINOR.PATCH`, not a prerelease or a branch target.
   Do not move an existing tag.
2. Watch **Publish Release Metadata**. The read-only verification job checks out
   the event SHA and verifies the tag against `Cargo.toml`, `VERSION` and all
   four archive checksums. After verification, two jobs run independently:
   - **Publish toggl to crates.io** runs only on a stable `release.published`
     event. It checks the live release ID, tag, target SHA and checkout before
     using OIDC and `cargo publish --locked --registry crates-io`.
   - **Publish Scoop manifest** uploads the generated manifest. For the latest
     stable release it triggers the [Homebrew update](#homebrew-tap) and waits
     for it. Check the summary for a missing tap token.
3. Verify the [published crate](https://crates.io/crates/toggl) and install it
   in a clean environment with `cargo install --locked toggl --version "=$version"`
   (`version` is the number without `v`). Compare `toggl --version` with `VERSION`.
   Check Scoop's URL/hash and the [Homebrew install](#homebrew-tap). Coordinate
   AUR `toggl-cli` and `toggl-cli-bin` updates with their maintainers; neither
   the AUR nor an external Scoop bucket is updated by this workflow.

## crates.io Trusted Publishing

### One-time setup

Configure these controls **before** adding a trusted publisher. A tag filter
alone does not restrict who can create a release tag or what workflow it runs.

1. In GitHub **Settings → Rules → Rulesets**, create an active **tag ruleset**
   for `v*`. Restrict creations to release maintainers via the bypass list.
   Restrict updates and deletions in a separate active `v*` tag ruleset without
   that bypass. The maintainer publishing the draft must be able to create its
   tag. Keep review protection on `main` and release only reviewed commits.
2. In **Settings → Environments**, create `crates-io`. Under **Deployment
   branches and tags**, choose **Selected branches and tags**. Add only a
   **tag** rule `v*`, no branch rules, reviewers, wait timer or secrets. This
   retains GitHub release publication as the only approval. If Actions are
   allow-listed, allow the pinned `rust-lang/crates-io-auth-action` as well as
   the existing checkout and Python setup actions.
3. Once the workflow is on `main`, sign in as an owner of `toggl`. Open
   [Settings → Trusted Publishing → Add](https://crates.io/crates/toggl/settings/new-trusted-publisher)
   and save the following exact values:

   | Field | Value |
   | --- | --- |
   | Publisher | GitHub |
   | Repository owner | `watercooler-labs` |
   | Repository name | `toggl-cli` |
   | Workflow filename | `release_publish.yml` (no directory) |
   | Environment name | `crates-io` |

   Confirm the saved entry includes the environment. Do not add a second entry
   without it or store a Cargo token. See the [crates.io guide](https://crates.io/docs/trusted-publishing)
   and [official authentication action](https://github.com/rust-lang/crates-io-auth-action).

### Safe verification

Run the release-tooling tests, actionlint and `cargo publish --dry-run --locked`
from [Automated gates](#automated-gates). These test the eligibility checks and
packaging without issuing credentials or uploading a crate. Do not republish
an old release or dispatch metadata as a test: it rewrites the Scoop asset and
cannot exercise OIDC. On the next real stable release, confirm authentication,
upload and token cleanup in the job log and verify the version on crates.io.
Only then consider enabling **Require trusted publishing for all new versions**
on the crate to reject API-token uploads.

### Recover a failed publication

GitHub, crates.io, Scoop and Homebrew are not atomic. Record which succeeded.
Never retag, rebuild published artifacts, yank a crate or delete a release as
an automatic rollback. Verify availability before announcing it.

- **Cargo:** inspect the failure and fix configuration or wait for an outage to
  clear. Within [GitHub's 30-day rerun window](https://docs.github.com/en/actions/how-tos/manage-workflow-runs/re-run-workflows-and-jobs),
  rerun **Publish toggl to crates.io** in the original `release` run, or use
  `gh run rerun --job JOB_ID`. Get the job's `databaseId` with
  `gh run view RUN_ID --json jobs --jq '.jobs[] | {name, databaseId}'`, not
  from a browser URL. If verification failed, rerun that failed gate first.
  Reruns use the original event and SHA; the Cargo job re-downloads and
  verifies the assets on retries. An existing,
  unyanked version is a no-op only if the downloaded crate matches the index
  checksum and its `.cargo_vcs_info.json` reports the same clean commit. A
  mismatch, yank, registry error or changed release requires investigation.
  After the rerun window, stop and plan a reviewed recovery; there is no
  manual Cargo dispatch or token fallback.
- **Scoop:** dispatch `release_publish.yml` with the published `tag` for
  metadata only. This never authenticates to crates.io and does not downgrade
  Homebrew. To retry Homebrew alone, use the tap workflow below.

## Homebrew tap

`GITHUB_TOKEN` cannot dispatch workflows in another repository. Create a
fine-grained token owned by `watercooler-labs` for **only** `homebrew-pkg`,
with **Actions: Read and write** and the automatic metadata permission. No
contents write permission is needed. Store it as an Actions secret in the CLI
repository using the interactive prompt, and rotate it before expiry:

```sh
gh secret set HOMEBREW_TAP_TOKEN --repo watercooler-labs/toggl-cli
```

The CLI workflow sends only the tag to the tap's `publish.yml` on `main`.
The tap checks the latest stable release, version and checksums, and installs
and tests one candidate on both Mac architectures and Linux. Only the tap's
own workflow can push its formula. An identical update makes no commit.

If the secret is missing, the workflow warns and prints the manual command.
If the update fails or times out, inspect the linked run first. Retry just the
[tap workflow](https://github.com/watercooler-labs/homebrew-pkg/actions/workflows/publish.yml)
with the current latest stable tag, without retagging or republishing:

```sh
gh workflow run publish.yml -R watercooler-labs/homebrew-pkg --ref main -f tag=v0.7.0
```

Confirm the run succeeded, then check the tapped formula in a clean environment:

```sh
brew update
brew install watercooler-labs/pkg/toggl-cli
brew test watercooler-labs/pkg/toggl-cli
"$(brew --prefix watercooler-labs/pkg/toggl-cli)/bin/toggl" --version
```

Use the full binary path to avoid testing an existing Cargo installation.

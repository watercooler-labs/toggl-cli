# Security and dependency maintenance

Please report suspected credential exposure privately through the repository's
GitHub security advisory interface, not in a public issue containing tokens.
Never attach unredacted `toggl api /me` output: it includes the API token.

## Local metadata cache

The cache stores private project/task/client names, workspace and tag metadata,
and profile email/default-workspace information in plaintext under the OS user
cache directory. Credential fingerprints isolate accounts without storing tokens;
raw `/me` responses and time entries must never be serialized to this cache.
Cache files use atomic replacement and private Unix permissions. Windows relies
on the user's cache-directory ACLs. Treat cache contents as private when sharing
support bundles. `toggl cache clear` clears the selected account's metadata, and
logout clears metadata before unregistering that profile. Server cooldown state
contains only timestamps, quota scopes, status codes, and workspace-to-organization
ID mappings and is retained. These mappings are learned from metadata already
requested by the CLI; no full workspace responses or credentials enter this state.

When adding cached resources, use explicitly whitelisted types, retain raw IDs
independently of display metadata, and test invalidation for both typed and raw
writes. Never satisfy authentication validation from cached profile information.

## Release checks

Use the pinned Rust toolchain and committed lockfile:

```sh
cargo audit --deny warnings
cargo test --locked --all-targets
```

CI checks every change and audits the default branch weekly. Vulnerabilities,
yanked packages, and informational warnings (including unmaintained crates)
fail the audit. Use `cargo tree --target all --invert <crate>` to find the
dependency that needs replacing or updating. Do not add blanket advisory
ignores to make a release pass.

After changing credential-store dependencies, run the native round-trip and
upgrade checks in [the release runbook](docs/releasing.md#manual-smoke-checks).
Checking the lockfile cannot verify that a new backend still reads an existing
user's token.

Release builds pin the compiler and dependencies, use SHA-pinned GitHub Actions,
and smoke-test extracted archives on native runners. Checksums detect corruption;
they are not independent signatures or a reproducible-build guarantee.

## crates.io publishing boundary

Publishing a stable GitHub release authorizes a registry upload. Protect `v*`
tag creation, updates and deletion, and restrict the `crates-io` environment
to release tags as described in the [runbook](docs/releasing.md#cratesio-trusted-publishing).
Review changes to `release_publish.yml`, release tooling, build scripts and
dependencies before tagging: the workflow and build run from the tagged commit.

Only the Cargo job has `id-token: write`. This permission applies to the whole
job, not just the authentication step. The pinned Rust action exchanges GitHub
OIDC for a short-lived crates.io token, masks it and requests revocation at job
cleanup. Only `cargo publish` receives `CARGO_REGISTRY_TOKEN`. Never save it in
logs, artifacts, caches or repository secrets. If the publishing path is
compromised, disable the workflow and remove its trusted publisher from the
crate settings before investigating release and registry activity.

# Security and dependency maintenance

Please report suspected credential exposure privately through the repository's
GitHub security advisory interface, not in a public issue containing tokens.
Never attach unredacted `toggl api /me` output: it includes the API token.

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

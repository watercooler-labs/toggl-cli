# Directory configuration

`toggl start` and `toggl log` can fill in time entry details from a TOML file.
For example, to use the same project throughout `/work/acme` but change the
entry description as you move between directories:

```sh
cd /work/acme
toggl config init
toggl config --edit
```

Replace the sample with this default block:

```toml
['*']
project = "{{base_dir}}"
description = "Work on {{current_dir}}"
tags = ["code"]
```

`{{base_dir}}` stays `acme` wherever you use this configuration.
`{{current_dir}}` changes with your working directory. Use `-C` to preview
the result in a subdirectory without starting a timer:

```text
$ toggl -C /work/acme/repos/shop/src/cart config active -v
# Configuration inherited from /work/acme

['*'] # active (default)
# workspace = "default"
description = "Work on cart"
project = "acme"
tags = ["code"]
billable = false
# profile = "default"
```

## Start from your own template

Keep your preferred settings in a TOML file. To reuse it by default, add
this line to your shell's startup file:

```sh
export TOGGL_CONFIG_TEMPLATE="$HOME/templates/work.toml"
```

`toggl config init` chooses a template in this order:

1. `--source <FILE>` (`-s`) for a one-off override. Relative paths resolve
   from the working directory, after applying `-C`.
2. `TOGGL_CONFIG_TEMPLATE`, which must be an absolute path so changing
   directories can't silently select another file.
3. The built-in template if the variable is unset or empty.

In a new directory, choose one of these commands:

```sh
toggl config init                               # Use the work template
toggl config init -s ~/templates/personal.toml  # Override it for this directory
TOGGL_CONFIG_TEMPLATE= toggl config init        # Use the built-in template once
```

`init` checks TOML syntax and copies the selected file exactly, without
expanding macros or adding built-in settings. An unreadable or invalid file
stops initialization instead of falling back to another template.

If the directory already has its own configuration, `init` skips template
selection entirely. Later edits to a template never change existing files.

Only copy templates you trust. [Shell commands](#shell-commands) can run
when you preview or use the new configuration.

## Macros

Use macros in `description`, `project`, `task`, `workspace` and individual
`tags`. Combine them with text, as in `"{{base_dir}}: {{current_dir}}"`.
Write built-in names without spaces inside the braces.

Directory macros return **names, not paths**. For example:

```text
/work/acme                       ← configuration defined here
/work/acme/repos/shop            ← Git repository on feature/checkout
/work/acme/repos/shop/src/cart   ← working directory
```

| Macro                 | Meaning                                    | Result             |
| --------------------- | ------------------------------------------ | ------------------ |
| `{{base_dir}}`        | Directory with the nearest configuration   | `acme`             |
| `{{parent_base_dir}}` | Parent of that directory                   | `work`             |
| `{{current_dir}}`     | Working directory, after applying `-C`     | `cart`             |
| `{{parent_dir}}`      | Parent of the working directory            | `src`              |
| `{{git_root}}`        | Git repository root                        | `shop`             |
| `{{parent_git_root}}` | Parent of the Git working tree             | `repos`            |
| `{{branch}}`          | Current Git branch                         | `feature/checkout` |
| `{{$ echo ready}}`    | Trimmed standard output of a shell command | `ready`            |

Git macros require `git` on your `PATH`. Outside a repository, `{{branch}}`
expands to an empty string and the two Git root macros fail. In a linked
worktree, `{{git_root}}` names the main checkout, while `{{parent_git_root}}`
uses the current worktree's parent.

### Shell commands

> [!WARNING]
> Only use configurations you trust. `toggl config`, `toggl config active`,
> `toggl start` and `toggl log` run shell commands **even in inactive blocks**.
> Use `toggl config list` or `toggl config --path` to locate files without
> running templates.

`{{$ command}}` runs in the working directory via `sh -c` on Unix or `cmd /C`
on Windows. Empty output replaces just the macro with an empty string. A
nonzero exit status stops configuration loading.

## Branch rules

Add a block below the default to use different settings on feature branches:

```toml
['^feature/']
project = "{{base_dir}}"
description = "Review {{branch}}"
```

Branch patterns are regular expressions. **The first match in file order wins.**
Use `['^main$']` for exactly `main`; `[main]` also matches `maintenance`.

`['*']` is the fallback outside Git or when no pattern matches. Blocks don't
merge: on `feature/checkout`, the description is `Review feature/checkout`
and the `code` tag from the default block doesn't apply.

## Fields

All fields are optional. `profile` and `billable` don't accept macros.

| Field         | Value                                                                                                               |
| ------------- | ------------------------------------------------------------------------------------------------------------------- |
| `description` | Entry text. Defaults to an empty string.                                                                            |
| `project`     | Exact name of an existing Toggl project.                                                                            |
| `task`        | Exact task name within `project`. Ignored without a project.                                                        |
| `tags`        | Array of strings, for example `["code", "{{current_dir}}"]`. Defaults to `[]`.                                      |
| `billable`    | `true` or `false`. Defaults to `false`; a billable project or `--billable` can still make the entry billable.       |
| `workspace`   | Exact workspace name. Omit it to use the account default. With a project, `log` uses its workspace.                 |
| `profile`     | Stored [profile name](../../README.md#profiles), not an API token. `--profile` and `TOGGL_PROFILE` take precedence. |

If a configured project or task doesn't exist, `toggl` leaves it unset
rather than creating it. An unknown workspace is an error.

## Which file am I using?

`toggl` stores files outside your project. It uses the working directory's
configuration if it has one. Otherwise it uses the nearest configured parent's
file. Files don't merge.

- `toggl config` shows all resolved blocks and marks the active one.
- `toggl config active` shows only that block. Add `-v` to either command to
  see the source directory on stderr.
- `toggl config list -v` pairs every configured directory with its file.

`toggl config --edit` and `toggl config --delete` act on the nearest file,
**even if it's inherited**. Check `toggl config --path` first, or run
`toggl config init` to give the current directory its own file without
changing the parent's.

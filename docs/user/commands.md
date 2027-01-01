# CLI command reference

[User guide](README.md) · [Getting started](getting-started.md)

Use this reference for exact command examples and effects. Run `dort --help` or `dort COMMAND --help` for the current build. Read-only commands never install packages. Writes and package-manager queries need their own preview and confirmation. For a complete first-time workflow, follow the [quick start](first-dotfile.md); for the terminal interface see [TUI controls](tui.md).

## Global options

- `--json`: structured output on stdout; errors on stderr.
- `--repo PATH`: use a registered repository for this command.
- `--dry-run`: preview only. No writes, locks, prompts or package-manager queries.
- `--yes`: approve supported noninteractive writes and package-manager queries. Setup script runs and reconciliation need their own interactive review.
- `--confirm-remove ID`: extra guard for deleting a file mapping.
- `--confirm-operation ID`: extra guard for keeping current files or archiving a damaged record.
- `--confirm-sensitive-name ID`: extra guard for Apply destinations whose names look sensitive.

JSON and nonterminal writes still need `--yes`.

## Interactive interface

The [TUI controls and keybindings](tui.md) guide explains interactive navigation, including [Overview](tui.md#overview). Use `dort` or `dort tui` to open Dort.

## Choose a command group

| Task | Reference |
| --- | --- |
| Create or attach a repository | [Clone or init](#clone-or-init) |
| View, adopt or apply ordinary mappings | [Files](#files) |
| Render generated configuration | [Generated file commands](commands-generated.md#cli) |
| Declare or inspect package requirements | [Tools](commands-tools.md#cli) |
| Choose active groups | [Profiles](#profiles) |
| Deploy selected tools, links and on-change scripts | [Environment](#environment) |
| Declare, review or recover setup scripts | [Scripts](#scripts) |
| Manage encrypted private files | [Secrets](#secrets) |
| Check Git status or update pins | [Git commands](commands-git.md) |
| Diagnose, recover or restore | [History and recovery](commands-recovery.md) |


## Files

The shorter top-level commands `dort status` and `dort plan` are read-only ways to inspect active file links and planned linking. Use `--profile NAME` to select a declared profile.

### Discover

```sh
dort files discover
```

Shows hidden HOME entries and `.config` entries. Contents stay unread.

### List

```sh
dort --repo PATH files list --profile dev
```

Shows active mappings and blockers without touching files or tools.

### Generated files and templates

[Manage generated files and templates on the command line](commands-generated.md#cli).

### Plan

```sh
dort --repo PATH files plan apply --profile dev
dort --repo PATH files plan adopt --id editor --source files/editorrc ~/.editorrc
dort --repo PATH files plan unmanage editor --mode keep
```

Previews only. No writes, backups or history records.

`adopt` copies an owned regular file into a new repository source and creates one mapping. `unmanage` previews restoring a local copy and removing the mapping and unused source.

### Apply

```sh
dort --repo PATH files apply --profile dev
```

Deploys all changed active links as one reviewed operation. Correct links are untouched. A destination whose name looks sensitive needs confirmation per mapping. Preview with `--dry-run`, then pass `--confirm-sensitive-name ID` for each listed mapping. In the TUI, confirm each mapping in the review. A destination whose contents look sensitive remains blocked.

### Add

```sh
dort --repo PATH files add --id editor --source files/editorrc ~/.editorrc
```

Adopts one existing regular file, adds a base-profile mapping and creates the link.

### Unmanage or delete

```sh
dort --repo PATH files remove editor --mode keep
dort --repo PATH files remove editor --mode remove
```

`keep` restores a regular local copy from the repository source, even if the link was deleted. `remove` deletes the local destination. Both remove the mapping and delete the source unless another mapping uses it.

For an unexpected destination, review with `--dry-run` first. With `--mode keep`, add `--keep-local` to preserve a regular local file or `--use-source` to back it up and restore repository contents. With `--mode remove`, add `--accept-drift` to back up and delete the unexpected file or link. A directory or special file must be moved aside first.

Compare readable text before choosing a copy:

```sh
dort --repo PATH files plan unmanage editor --mode keep --diff
```

The comparison prints file contents and cannot use `--json`. In the TUI review, choose **View diff** (`v`). Binary, large, or unavailable copies show a reason instead.

These commands support ordinary-file link mappings only. Add `--confirm-remove editor` for an extra deletion guard.

## Secrets

Open **Files → Secrets → Add secret** to register an ID and local path. See [Secrets](secrets.md) for setup and key recovery.

| Command | Effect |
| --- | --- |
| `dort secrets add ID TARGET` | Review and register a secret ID and local path. |
| `dort --yes secrets init` | Set up this computer's private key and show its public key. |
| `dort secrets recipients` | List the repository's public keys. |
| `dort --yes secrets recipients add [PUBLIC_KEY]` | Add a public key. Omit it to use this computer's public key. |
| `dort secrets list` | List declared secret IDs and local paths. |
| `dort secrets import ID` | Review and save an encrypted copy of an existing local file. The local file stays unchanged. |
| `dort secrets edit ID` | Use the editor to create a new secret or edit an encrypted copy, then review the save. |
| `dort secrets deploy ID` | Review and deploy a private local copy. |

Confirm at the prompt or use `--yes` in scripts. `--dry-run` previews without writing or opening the editor.

## Profiles

```sh
dort profiles list
dort profiles set work off
dort profiles set work on
dort profiles set work defaults
dort profiles list --profile work
```

`base` is always on. A temporary `--profile` wins over the saved choice, which wins over repository and platform defaults. Saved choices affect only the selected registered repository. Saving a choice leaves files and tools in place. An installed link can appear as **No longer selected** until you remove it separately.

See [profile selection](profiles-and-tools.md) for the interactive workflow.

## Clone or init

```sh
dort --dry-run clone https://example.org/dotfiles.git /path/to/new-repository
dort --dry-run clone git@example.com:owner/dotfiles.git /path/to/new-repository
dort clone /absolute/path/to/local/source /path/to/new-repository
dort init /path/to/new-repository
dort init /path/to/existing-repository
dort repo forget /path/to/registered-repository
```

`clone` accepts an HTTPS URL without credentials, an SSH source or an absolute local Git path. SSH clone uses system OpenSSH, your SSH agent and `~/.ssh/known_hosts`. The destination must be new and its parent must exist. Dort keeps a clone with an invalid `dort.toml` without registering it. Fix the manifest, then attach the clone with `dort init PATH`. For a private HTTPS repository that needs a token or password, clone with Git outside Dort, then attach it with `dort init PATH`. Clone leaves Home targets, profile choices, and packages unchanged.

`init` creates a local repository or attaches an existing Git tree. In the TUI, use **Clone repository** or **Create or attach** in **Overview**. If a clone needs repair, choose **Repair manifest** on the clone result.

In **Overview → F2 More**, set the startup repository, forget a registration, or reconnect a moved repository. Forgetting switches reviewed pinned links back to the live checkout, then removes the registration. The links keep pointing into the checkout. If a switch fails, links already switched stay live and the repository stays registered. Forgetting leaves the repository, Home files, history, backups, and operation records in place. Moving the unused repository state folder out of Dort's state directory is a manual cleanup step. Reconnecting keeps saved choices and history. Check existing Home links after moving a repository.

## Environment

See the [environment workflow](environment.md) for a guided explanation and recovery examples.

```sh
dort environment plan
dort environment check
dort --dry-run environment apply
dort environment apply
dort environment apply --skip-scripts
dort --dry-run environment resume
dort environment resume
dort --dry-run environment abandon
dort environment abandon
```

`dort environment check` prints the results and saves nothing. **Apply** and **Resume** check selected tools before you review the plan. Review the package-manager commands and the plan separately. **Plan** and `--dry-run` skip package managers, so tool status can be unknown. Use `--profile NAME` to add a profile.

Review tools, links and pending scripts together before applying. A required tool must be selected and available at the checked version before a dependent link changes. A blocked initial plan makes no changes. Package managers may install dependencies. A run can stop after earlier steps complete. Dort does not roll back packages. Pending on-change scripts need separate approval after tools and files finish. The CLI reviews them in order; in the TUI choose Resume for each next eligible review. `--skip-scripts` or `--yes` leaves pending scripts unapproved and the environment run incomplete.

If a run stops, review **Resume**. Dort rechecks confirmed work without reinstalling it. Resume checks uncertain installs before continuing. Repair the tool if the check cannot confirm its version. Changed declarations, choices, files, or approved effects can block the old resume. An uncertain script needs [reconciliation](scripts.md#history-and-recovery), not automatic replay.

An unfinished run cannot be replaced with a new plan. If Resume is blocked and you want to start over, review **Abandon environment run**. Dort keeps the old run record and leaves completed links and packages in place. Before retrying an uncertain install, review a new plan. An unresolved record in **Tools History** (`dort tools attempts`) is informational and does not block a later install. Dort does not upgrade, downgrade, or uninstall a mismatched package. Use the package manager outside Dort to select the declared version, or correct the declaration, then check again.

In the TUI, open **Overview → Environment** with `3`, or choose **Review environment**. Press `c` or choose **Check environment** to review and run the checks, including package-manager checks for the selected tools. Dort returns to the updated environment review. Check results stay in memory until you quit or the inputs change. Press `c` to refresh them. Checking does not apply files or install packages. To continue after a stopped run, choose **Review resume** (`s`) directly on the blocked plan, or open **Environment run** in **History → Interruptions** and choose **Review resume**. To keep completed changes and start over, choose **Review abandon** (`x`) on the blocked plan or on the run record.

## Scripts

See [Run setup scripts](scripts.md) for the full TUI and environment workflow.

From a registered repository, track the source file with Git before running it:

```sh
dort scripts add setup-local-bin scripts/setup-local-bin.sh
dort scripts list
dort scripts show setup-local-bin
dort scripts run setup-local-bin --dry-run
dort scripts run setup-local-bin
dort scripts edit setup-local-bin scripts/setup-local-bin.sh --policy on-change
dort scripts remove setup-local-bin --dry-run
```

Add and Edit take a complete declaration. Remove deletes only the declaration, leaving the source and previous effects. For declaration options:

| Option | Meaning |
| --- | --- |
| `--description TEXT` | Optional description |
| `--interpreter sh\|bash` | System shell; default sh |
| `--script-profile NAME` | Profile for this declaration; repeat as needed; default base |
| `--requires ID` | Required installed tool; repeat as needed |
| `--requires-file ID` | Required deployed file; repeat as needed |
| `--arg VALUE` | Literal argument; repeat as needed |
| `--policy manual\|on-change` | Run policy; default manual |
| `--interactive` | Use the foreground terminal for prompts; output is not captured or exported |
| `--input PATH` | Tracked text input under scripts/; repeat as needed |
| `--after ID` | Preceding on-change script; repeat as needed |
| `--timeout-seconds SECONDS` | 1 to 3600 seconds; default 300 |

Use `--repo PATH` to select a registered repository and `dort scripts --profile NAME list` to include a profile for the command. List, Show, History and dry-run execution support `--json`. Declaration changes use text output. Actual execution requires a terminal and a fresh review; omit `--yes` and `--json`. If a script requires tools, approve the checks separately.

### On-change scripts

```sh
dort scripts add setup-nvim scripts/setup-nvim.sh --policy on-change \
  --requires neovim --input scripts/nvim-settings.conf
dort environment plan
dort environment check
dort environment apply
dort environment resume
```

This example assumes the Neovim tool and both tracked script files already exist. Dort identifies pending on-change scripts from their reviewed source, arguments, inputs, tool versions, deployed file contents and prior on-change dependencies. A successful execution records evidence for future checks. See the [script workflow](scripts.md#choose-when-to-run-on-change).

### Script history

```sh
dort scripts history
dort scripts history --id RECORD_ID
dort scripts rebuild-history --dry-run
dort scripts rebuild-history
dort scripts reconcile ATTEMPT_ID --dry-run
dort scripts reconcile ATTEMPT_ID --cleanup
dort scripts cleanup ATTEMPT_ID
```

Script history and on-change hashes use the local `state.db` index. Older private attempt records are imported once. Normal history and on-change checks query the index. Rebuild only when necessary, for example after using an older Dort version that writes attempt records without updating the index. Rebuild reads those saved records, never runs scripts and can finish publishing an interrupted metadata record.

Reconcile after inspecting a failed or interrupted attempt and dealing with its effects. Cleanup removes a verified leftover snapshot when eligible. Both require a dedicated terminal review. Reconciliation never records a new success. For details see [History and recovery](scripts.md#history-and-recovery).


## Manifest

```sh
dort doctor
dort --json doctor
dort config reset --dry-run
dort config reset
dort manifest check --manifest /path/to/dort.toml
dort --repo /path/to/dotfiles manifest check --profile dev
```

`doctor` shows host and local state paths and checks local configuration and the state database. It exits with code 4 and names a next step when either needs attention.

When local configuration cannot be read, `dort config reset` saves the original beside it and starts with default settings. Repository files, managed files, and operation records stay in place. The TUI offers the same action under **Overview → F2 More → Repair local configuration**. If the state database is damaged, `doctor` explains how to start a new database without losing saved operation records. Package checks stay manual.

`manifest check` validates declarations and profiles. It also warns about unreferenced files in dotfile source folders. Sources for every profile and operating system count as references. Warnings leave the manifest valid and do not delete files. Live home files and installed tools belong to the other checks. `--manifest` takes no `--repo`.

## Git

[View Git status, open Lazygit, and review incoming changes](commands-git.md).

## History and recovery

[Inspect past operations and recover interrupted work](commands-recovery.md).

## Exit codes

| Code | Meaning |
| --- | --- |
| 0 | Success |
| 1 | I/O failure or unavailable data |
| 2 | Invalid input, configuration or unsupported host |
| 3 | Another Dort process holds the write lock |
| 4 | Blocked or incomplete environment, failed script run, a generated update or recovery blocker, or a doctor check that needs attention |

Exit 4 still prints the full report on stdout. JSON errors go to stderr.

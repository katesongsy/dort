# Command reference

[User guide](README.md) · [Getting started](getting-started.md)

Read-only commands never install packages. Writes and package-manager queries need a preview and confirmation.

## Global options

- `--json`: structured output on stdout; errors on stderr.
- `--repo PATH`: use a registered repository for this command.
- `--dry-run`: preview only. No writes, locks, prompts or package-manager queries.
- `--yes`: approve noninteractive writes and package-manager queries.
- `--confirm-remove ID`: extra guard for deleting a file mapping.
- `--confirm-operation ID`: extra guard for keeping current files or archiving a damaged record.
- `--confirm-sensitive-name ID`: extra guard for Apply destinations whose names look sensitive.

JSON and nonterminal writes still need `--yes`.

## Interactive interface

Run `dort` or `dort tui`.

- `F1`: Help.
- `Ctrl-P`: Choose a repository. On Overview, `p` also chooses a repository. `Ctrl-T`: Open its profiles. You can also click the scope in the header. Leave a review before switching.
- `F2`: More actions, including Scripts and About.
- Sections: Overview `o`, Files `f`, Tools `t`, Scripts `k`, History `h`, Manifest `z`, Git `g`. Press `F5` to refresh the current page.
- `r`: open Recovery to review interruptions, or review a run in Scripts / Declared.
- `Enter`: open the selected item or invoke the primary action.
- `Esc`: back.
- `q` / `Ctrl-C`: quit. Active work finishes first.

Use Up and Down to move through lists. Wide lists show details for the selected row on the right. Press `Enter` to read the details, `Tab` to move focus, and `Esc` to go back. `F3` also opens details in Ignored paths, the repository picker and the standalone profile picker.
`Ctrl-F` and `Ctrl-B` work like `PgDn` and `PgUp` to scroll or move the selection in the active view. They do not page while a filter, single-line field, secret field, or operation ID field has focus. Use `/` where a filter is offered.
Named actions start checks, installs or reviews. Numbers switch collection tabs; in fields and filters they are text.

Press `Tab` to enter a form. In a text field, use Left and Right to move the cursor, and Home and End to jump to either end. In a path field, `~` means your home folder when the field accepts a home path. Repository source paths stay relative to the repository.

In the template editor and the manifest repair editor, `Ctrl-F` and `Ctrl-B` page through the text just like `PgDn` and `PgUp`.

Press `Tab` on a partial path to complete it. If several names match, choose one with the arrow keys and Enter. Use Down or `Shift-Tab` to leave a focused path field without completing it. Press `F7` to browse. Enter opens a folder or picks a file, Space uses the current folder, and Left goes up one folder. Esc cancels without changing the field. A chosen path fills the field for you to review.

Reviews show exact effects. Confirm once. Help keeps drafts; choosing another destination drops approval. A window below 48×14 clears approval. If `dort.toml` changes during an Apply review, open a fresh review before approving.

After a failure, choose Done to return and press `F5` to refresh. Approval is never replayed. Open History (`h`), then press `r` to open Recovery. A blocked earlier operation names its repository and action; open Recovery.

### Overview

If Yazi is on your PATH when Dort starts, press `y` or choose **Open Yazi** in **F2 More**. Yazi opens the repository folder. Quit Yazi to return to Overview.

### Files
Press `f` to open **1 Managed**. Use `2` for **Discover**, `3` for **Ignored paths**, `4` for **Generated**, and `5` for **Templates**. `g` opens Git. Dort refreshes the managed list after an external edit to `dort.toml` once you close any open draft or review.
- **Managed:** `u` Unmanage restores a local copy and removes the mapping and unused repository source. With marks present, `u` unmanages all marked files. `m` Manual adopt opens an adoption draft. `a` applies the selected mapping, or all marked mappings when marks exist. Apply on Overview reviews all active files. `p` pins the selected link, or all marked links when marks exist. `s` switches the selected pinned link to live, or all marked pinned links when marks exist.
- **Discover:** `a` adopts the selected file, or all marked files when marks exist. `i` Ignore reviews excluding the selected path from discovery. Press `F5` to rescan after changes outside Dort.
- **Ignored paths:** `Enter` opens the details for the selected path. `u` Unignore reviews removing it. The path stays where it is.
- In **Managed**, use **Add file mapping** for a file already in the repository. Select a mapping and use **Edit file mapping** to change its declaration. Review and save before applying. Adoption also lets you choose active profiles.
- In **Managed** and **Discover**, `Space` marks or unmarks. Hidden marks still count. Press `x` to clear marks. Press `=` to expand all tree groups and `-` to collapse all groups. In file lists, `Home` and `End` select the first and last rows. `Delete` clears the display filter.
- **Delete file** (`d`) removes the local destination, mapping, and unused repository source for the selected mapping, or for all marked mappings when marks exist. Review the paths and any changed destination before approving.
#### Generated files

[Work with generated files](commands-generated.md#generated-files) and [repository templates](commands-generated.md#repository-template-files).

## Tools

[Check, inspect, and install tools](commands-tools.md).

## Files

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
dort --repo PATH files plan unmanage editor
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

From **Overview**, open **Profiles** with `2`, then choose **New profile**. Enter a name, then press **Space** on each default row to turn it on or off. **All hosts** turns the profile on everywhere; **macOS** and **Linux** turn it on for that platform. Leave all three off for an optional profile. **Edit profile defaults**, **Rename profile**, and **Delete profile** let you pick an existing profile first. Only unused profiles can be deleted. Press **F1 Help** for field details.

In **Overview → Profiles**, select a profile and choose **Local choice**. Select **Use defaults**, **On**, or **Off**, then review and save.

## Clone or init

```sh
dort --dry-run clone https://example.org/dotfiles.git /path/to/new-repository
dort --dry-run clone git@example.com:owner/dotfiles.git /path/to/new-repository
dort clone /absolute/path/to/local/source /path/to/new-repository
dort init /path/to/new-repository
dort init /path/to/existing-repository
```

`clone` accepts an HTTPS URL without credentials, an SSH source or an absolute local Git path. SSH clone uses system OpenSSH, your SSH agent and `~/.ssh/known_hosts`. The destination must be new and its parent must exist. Dort keeps a clone with an invalid `dort.toml` without registering it. Fix the manifest, then attach the clone with `dort init PATH`. For a private HTTPS repository that needs a token or password, clone with Git outside Dort, then attach it with `dort init PATH`. Clone leaves Home targets, profile choices, and packages unchanged.

`init` creates a local repository or attaches an existing Git tree. In the TUI, use **Clone repository** or **Create or attach** in **Overview**. If a clone needs repair, choose **Repair manifest** on the clone result.

In **Overview → F2 More**, set the startup repository, forget a registration, or reconnect a moved repository. Forgetting switches reviewed pinned links back to the live checkout, then removes the registration. The links keep pointing into the checkout. If a switch fails, links already switched stay live and the repository stays registered. Forgetting leaves the repository, Home files, history, backups, and operation records in place. Moving the unused repository state folder out of Dort's state directory is a manual cleanup step. Reconnecting keeps saved choices and history. Check existing Home links after moving a repository.

## Environment

```sh
dort environment plan
dort environment check
dort --dry-run environment apply
dort environment apply
dort --dry-run environment resume
dort environment resume
dort --dry-run environment abandon
dort environment abandon
```

`dort environment check` prints the results and saves nothing. **Apply** and **Resume** check selected tools before you review the plan. Review the package-manager commands and the plan separately. **Plan** and `--dry-run` skip package managers, so tool status can be unknown. Use `--profile NAME` to add a profile.

Review tools and links together before applying. A required tool must be selected and available at the checked version before a dependent link changes. A blocked plan makes no changes. Package managers may install dependencies. Dort does not roll back packages.

If a run stops, review **Resume**. Dort rechecks confirmed work without reinstalling it. Resume checks uncertain installs before continuing. Repair the tool if the check cannot confirm its version. Changed declarations, choices, files, or approved effects can block the old resume.

An unfinished run cannot be replaced with a new plan. If Resume is blocked and you want to start over, review **Abandon environment run**. Dort keeps the old run record and leaves completed links and packages in place. Before retrying an uncertain install, review a new plan. An unresolved record in **Tools History** (`dort tools attempts`) is informational and does not block a later install. Dort does not upgrade, downgrade, or uninstall a mismatched package. Use the package manager outside Dort to select the declared version, or correct the declaration, then check again.

In the TUI, open **Overview → Environment** with `3`, or choose **Review environment**. Press `c` or choose **Check environment** to review and run the checks, including package-manager checks for the selected tools. Dort returns to the updated environment review. Check results stay in memory until you quit or the inputs change. Press `c` to refresh them. Checking does not apply files or install packages. To continue after a stopped run, choose **Review resume** (`s`) directly on the blocked plan, or open **Environment run** in **Recovery** and choose **Review resume**. To keep completed changes and start over, choose **Review abandon** (`x`) on the blocked plan or on the run record.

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
| 4 | Blocked plan, incomplete generated update, recovery blocker, or a doctor check that needs attention |

Exit 4 still prints the full report on stdout. JSON errors go to stderr.

## Scripts

Create a shell script in the repository's `scripts/` folder and track it with Git. Open **Scripts (k)** then use **1 Declared**, **2 Sources** or **3 History**.

- **1 Declared:** Add (a), Edit (e), Remove (d). Enter opens details; **Review run (r)** prepares the selected script. In Add or Edit, Tab moves through fields; Space opens a picker for the source, shell, policy, profiles, required tools and files, inputs and preceding scripts. Space toggles multiple choices; Enter applies them to the draft. Enter in the form opens the save review. Removing a declaration leaves its source and previous effects in place.
- **2 Sources:** Lists files under `scripts/`, including undeclared sources. New source (n), Enter to view, Edit (e). Ctrl-S opens the save review. Track saved sources and inputs with Git before execution.
- **3 History:** Enter opens attempt details. F6 loads another page of older attempts; F5 refreshes the newest page. Reconcile effects (u) acknowledges an unsuccessful or interrupted attempt; Review cleanup (x) removes a reviewed remaining private snapshot after reconciliation.

Use Tab to switch between the list and details, Esc to go back from details, and F5 to refresh.

Read the review and press y to approve. Ctrl-C requests cancellation of a running script; it does not roll back existing effects.

```sh
dort scripts add setup-nvim scripts/setup-nvim.sh --requires neovim
dort scripts list
dort scripts show setup-nvim
dort scripts run setup-nvim --dry-run
dort scripts run setup-nvim
dort scripts history
dort scripts history --id RECORD_ID
```

Script history and on-change hashes use Dort's shared local `state.db` index. The previous private execution records are imported once; normal history and on-change checks query the index instead of scanning folders. Use `dort scripts rebuild-history` to rebuild it from saved records if necessary. The rebuild never executes scripts. An interrupted metadata write can finish publishing its saved record before the index is rebuilt. Rebuild after using an older Dort binary that writes script records without updating the index. Failed or interrupted attempts remain visible and do not replace successful change evidence.

`scripts edit` takes a complete replacement declaration with the same options as add. `scripts remove ID` removes the declaration only. Git and the local machine keep the script and its effects.

Use `--repo PATH` and `scripts --profile NAME` to select the scope. List, Show and dry run support `--json`. Actual execution requires a terminal and explicit review, even if the script was run before. `--yes` does not approve a script run.

Dort checks required tools and deployed files, reviews the full script, and runs a private copy. Changes detected after review require another review. Valid pinned files can satisfy script prerequisites; Dort verifies the deployed pinned content. Unrelated pins do not block a script. The script starts in a temporary snapshot directory with the reviewed source and a private temporary directory. It receives Home, account name, absolute PATH entries and a fixed C locale; other environment variables are not inherited. Declare any additional tracked text files under `scripts/` with `--input PATH` so they are copied into the reviewed snapshot.

**Review scripts carefully.** They have your normal filesystem and network access. Dort does not sandbox or roll back scripts. Ctrl-C cancels; a timeout stops the process group. A deliberately detached process may survive. Output is limited to 64 KiB per stream and is not saved in history. An interrupted run may have made changes. Reconcile those effects before you explicitly run it again.

### On-change scripts

Set the policy to `on-change` and optionally select tracked input paths and script dependencies:

```sh
dort scripts add setup-nvim scripts/setup-nvim.sh --policy on-change \
  --requires neovim --input scripts/nvim-settings.conf

dort environment plan
dort environment check
dort environment apply
dort environment resume
```

Dort selects scripts after tools and files are verified. The first successful setup runs once; if the approved script bytes, literal arguments, shell, input content, relevant tool versions, deployed file content or an `after` dependency's successful fingerprint changes, the script becomes pending. Unrelated Git commits do not trigger a run.

Environment Apply reviews each eligible script separately. After tool or file changes have finished, Dort prepares a fresh review. The interactive CLI continues through the reviews in dependency order; from the TUI choose Resume to review the next eligible script. A declined review leaves work pending.

Use `dort environment apply --skip-scripts` to apply files and tools without scripts. `--yes` also never authorizes an on-change script, and pending scripts produce an incomplete run. Complete it later with interactive Environment Resume. A failed script stops later scripts. An interrupted attempt has unknown effects; reconcile them and explicitly rerun from Scripts, or abandon the environment run before reviewing a new plan. Dort never silently replays an uncertain script. Once you have checked that the script and detached children have stopped and reconciled the machine, open Scripts / History and choose Reconcile effects. Use Review cleanup for a verified leftover snapshot. The next Environment Resume still requires a fresh script review.

```sh
dort scripts reconcile ATTEMPT_ID --dry-run
dort scripts reconcile ATTEMPT_ID --cleanup
dort scripts cleanup ATTEMPT_ID
```

These commands require dedicated terminal review. Reconciliation is not a successful execution and does not update the success fingerprint. Older attempts without a recorded snapshot identity cannot be cleaned automatically.

Running a script explicitly from Scripts always requires review, even if it is up to date. Keep scripts idempotent. This change detector identifies declared inputs, not arbitrary drift on your machine. Clone, fetch, sync, attach and plan never execute script code.

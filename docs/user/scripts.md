# Run setup scripts

Some setup steps are more than a package or a dotfile: creating an application directory, preparing a development cache, or configuring a tool after its package and configuration are present. Save those steps as reviewed shell scripts in your Dort repository.

Dort supports two policies:

| Policy | When Dort runs it |
| --- | --- |
| Manual | When you explicitly review and approve a run |
| On-change | When a reviewed environment run finds that declared inputs have changed or no successful run is recorded |

Both require a separate script review. Read the code before approving, including scripts in a repository you cloned.

## Create your first script

This example creates your user-local executable directory. It is safe to run repeatedly and needs no package declaration.

1. Open **Scripts** (`k`), then **2 Sources**.
2. Choose **New source** (`n`) and enter `scripts/setup-local-bin.sh`. Enter this shell text in the editor:

```sh
#!/bin/sh
set -eu
mkdir -p "$HOME/.local/bin"
```

3. Press Ctrl-S to review saving the source. Use Git to track the new file before running it.

From your repository folder:

```sh
git add -- scripts/setup-local-bin.sh
```

4. Open **1 Declared**, choose **Add** (`a`), enter the ID `setup-local-bin`, and pick the source you just tracked. Leave the shell as `sh` and policy as Manual. Pick profiles and prerequisites if needed. Review and save the declaration.

Your manifest now contains an entry like this:

```toml
[[scripts]]
id = "setup-local-bin"
source = "scripts/setup-local-bin.sh"
interpreter = "sh"
policy = "manual"
```

Git stores the script and its declaration. Commit both when you are happy with the setup.

## Review and run

Select the declared script. Press **Review run** (`r`) to see the actual code, arguments, interpreter and prerequisites. If the script requires declared tools, Dort first reviews the package-manager checks. Required files must be selected and deployed.

The Declared queue shows the policy separately from the last observed state. Known blockers, such as an inactive profile, untracked source, missing required file or unsuccessful preceding script, replace Review run with an appropriate next step. Unknown prerequisites are checked during review, not by navigating the queue. Press F5 after changing a source or prerequisite outside Dort. Press `/` to filter declared scripts or source paths; Enter or Esc leaves the filter and Delete clears it. Source discovery runs when opening or refreshing Sources, or opening a declaration form, not when looking at History.

Read the script review and press `y` when you want to run it. Dort verifies that the reviewed source, prerequisites and scope still match before executing a private copy. A changed source needs a fresh review.

The result shows the exit status and captured output. For this example, check that `~/.local/bin` exists. A successful run adds an attempt to **Scripts → 3 History**.

The same workflow is available from your terminal:

```sh
dort scripts add setup-local-bin scripts/setup-local-bin.sh
dort scripts list
dort scripts run setup-local-bin --dry-run
dort scripts run setup-local-bin
```

Use Add in the TUI or the CLI declaration command, whichever you prefer. Actual execution needs the terminal and a fresh review.

## Allow terminal prompts

For scripts that ask questions, edit the declaration in **Scripts → 1 Declared**. Set **Execution** to **interactive terminal**, then review and save. Keep **captured** for scripts that need no input. This choice is independent of Manual or On-change.

From the CLI, add `--interactive` to the complete Add or Edit declaration:

```sh
dort scripts edit setup-local-bin scripts/setup-local-bin.sh --interactive
```

Review and approve the run as usual. Dort temporarily leaves the TUI so the script can use your foreground terminal for input and output. If the reviewed script invokes `sudo`, respond to its normal prompt there. Dort runs as your normal user and does not elevate privileges itself. When the script finishes, fails, times out or receives Ctrl-C, Dort returns to the TUI. A stopped script is ended so Dort can reclaim the terminal.

Terminal output is not captured, kept in history or available for output export. The result still shows the script's outcome. A foreground terminal is required. `--yes` never approves a script run, including an interactive on-change script.

## Choose when to run on change

Edit the declaration and select the **On-change** policy. You can also edit the complete declaration from the CLI:

```sh
dort scripts edit setup-local-bin scripts/setup-local-bin.sh --policy on-change
```

Under **Overview → Environment**, check and review the environment. Dort installs eligible missing packages and applies ordinary links first. It verifies the script's prerequisites and identifies pending on-change work. Each script needs its own approval. In the TUI, choose **Resume** for the next eligible review; the interactive CLI continues through the reviews in order.

Dort considers an on-change script pending when no matching successful execution is recorded, or when its declared evidence changes:

- Script contents, shell, literal arguments or execution mode.
- Declared input file contents.
- Relevant installed tool versions.
- Required deployed file contents, including valid pinned content.
- The successful change fingerprint of an earlier on-change script listed in `after`.

Unrelated Git commits do not make a script pending. Changing a file on your machine that the script never declares as an input may not trigger it. Keep scripts idempotent, and use an explicit reviewed run when you need to repeat work.

To leave scripts pending while applying packages and links, use:

```sh
dort environment apply --skip-scripts
```

An unattended `--yes` run also leaves pending scripts unapproved. Resume interactively later. Clone, attach, fetch, sync and plan do not run setup scripts.

## Require tools, files and inputs

Use the declaration pickers when a setup step depends on other parts of your repository:

- Required tools: selected, installed tools whose package state Dort can verify. Choose the runtime for npm tools under **Tools → 4 Settings**.
- Required files: active, deployed ordinary mappings. Dort checks the content of valid pinned links; unrelated pins stay in place. Deploy required generated files separately before reviewing the script. Secret mappings cannot be script prerequisites.
- Inputs: additional Git-tracked text files under `scripts/`. Dort copies them into the reviewed temporary directory, preserving repository-relative filenames.
- After: IDs of earlier on-change scripts that must be up to date before this one runs.

See [Script manifest fields](manifest.md#scripts) for the available fields, types and limits.

The shell runs with the temporary snapshot as its working directory, rather than the checkout. Use declared input paths, such as `scripts/settings.conf`, or deliberate paths under `$HOME`. The process receives HOME, PATH, account name when available, a private temporary directory and the C locale. Dort does not inherit other environment variables. Arguments are passed literally. Captured scripts have closed standard input. Interactive scripts receive the terminal on all three standard streams.

Scripts have your normal filesystem and network access. The private snapshot identifies reviewed code and inputs; it is not a sandbox. Review any commands that write files, retrieve remote code or start processes.

## History and recovery

Open **Scripts → 3 History** to see attempts for the selected repository, ordered newest first with their UTC start date and outcome. Enter opens the selected attempt; F5 refreshes and F6 loads older matching pages. An exclamation mark beside the outcome means its effects have not yet been reconciled.

Press `/` to search the indexed history. Enter applies the filter, Esc leaves it without changing the applied query, and Delete clears it. Search by exact script ID (for example `setup-local-bin`), any outcome (`status:failed`, `status:succeeded`, `status:spawn_failed`, `status:timed_out`, `status:cancelled` or `status:interrupted`), or UTC start date (`since:2026-01-01`). Combine criteria, for example `setup-local-bin status:failed since:2026-01-01`.

A failed or interrupted script may have made changes. Ctrl-C requests cancellation, and the configured timeout stops the process group; deliberately detached children may survive. For captured scripts, Dort limits output to 64 KiB per stream and does not keep the output in history. The captured result screen offers **Review output export** (`e`) for the current run. Review the exact destination and approve with `y` to create a private plaintext copy (mode 0600) under Dort local state, outside the repository. Output can contain credentials or personal data; no copy is saved unless you explicitly approve it, and existing copies are never overwritten. Remove the copy when no longer needed.

If a script stopped:

1. Check that the script and any detached children have stopped. Inspect and reconcile the actual effects on your machine.
2. In Scripts / History, choose **Reconcile effects** for the failed attempt. Review and confirm.
3. If a verified private snapshot remains, choose **Review cleanup** and approve removal.
4. Review a new explicit run if you need to repeat the script, or choose Resume in Environment to continue eligible work after a fresh review. If the old plan is no longer appropriate, review Abandon before starting a new one.

Reconciliation records that you dealt with the attempt. Only a successful execution updates the last successful change evidence. Older snapshots without verifiable identity cannot be cleaned automatically.

History and successful on-change evidence use Dort's local database. If you ran an older binary that wrote attempt records without updating the index, see [Script history commands](commands.md#script-history).

Removing a declaration leaves its source, past attempts and earlier effects intact.

[Environment workflow](environment.md) · [Script CLI reference](commands.md#scripts) · [Script manifest fields](manifest.md#scripts)

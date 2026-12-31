# Reproduce your development environment

Use Environment to review your selected tools, ordinary dotfile links and on-change scripts together. This is particularly useful when you set up a new machine or enable a different profile.

You need a registered Dort repository. If you haven't created or attached one, follow the [quick start](first-dotfile.md) or [second-machine guide](another-machine.md) first.

## Plan, check and apply

Open **Overview → Environment**.

If npm is part of your setup, first choose the local Node and install location under **Tools → 4 Settings**. If Node needs installing, install it from Tools or externally, then select the runtime and refresh the check.

The initial plan reflects the manifest, selected profiles and known local observations. It may need fresh tool results. The following sequence is safe to use on a newly attached machine:

1. **Check environment.** Review the package-manager queries and approve **Run checks**. Dort returns to the updated plan.
2. **Review the plan.** Inspect missing packages, tool prerequisites, proposed source and destination paths, and any blockers. Correct blockers before continuing.
3. **Run environment.** Confirm the reviewed changes. Dort installs eligible missing packages before applying links that require them.
4. **Review any pending scripts.** After tools and files finish, Dort presents a separate script review. Approve only code you understand. Choose Resume in the TUI for each next eligible script.
5. **Verify the result.** Refresh the Managed and Declared lists and check the actual files and packages. Inspect script attempt results under **Scripts → History**.

Package-manager checks can read configuration and change caches. Installation can run provider code and install dependencies. Dort does not sandbox package managers or undo their installations.

A blocked initial plan makes no changes. A run can stop after earlier steps have completed. Already correct links and confirmed installed tools remain in place. A mismatched package version requires you to correct the declaration or select the required version outside Dort.

## CLI example

Use a registered repository and select any optional profile:

```sh
dort --repo "$HOME/dotfiles" environment plan --profile dev
dort --repo "$HOME/dotfiles" environment check --profile dev
dort --repo "$HOME/dotfiles" --dry-run environment apply --profile dev
dort --repo "$HOME/dotfiles" environment apply --profile dev
```

Replace `dev` with a profile declared in the manifest, or omit it. Commands using the actual package manager review its queries separately. A pure plan or dry run skips package-manager calls, so tool status can remain unknown. The actual Apply command makes fresh checks and reviews its effects.

## What's included?

| Resource | Apply behavior |
| --- | --- |
| Selected Homebrew/npm tools | Check, install eligible missing packages |
| Selected ordinary link mappings | Apply when prerequisites and paths are safe |
| Correct existing links/packages | Leave unchanged |
| On-change scripts | Review each pending script after tools and files are verified |
| Manual scripts | Run only from Scripts or an explicit CLI command |
| Generated or encrypted files | Deploy separately |
| Pinned incoming versions | Activate separately |

See [setup scripts](scripts.md), [generated files](commands-generated.md), [secrets](secrets.md) and [pinned updates](sync.md).

Use `dort environment apply --skip-scripts` to apply tools and ordinary links while leaving scripts pending. An unattended `--yes` run never approves on-change scripts. Pending scripts leave the run incomplete until reviewed in an interactive session.

## Resume a stopped run

An environment run that stops may leave completed installations, link changes or script effects. Choose **Review resume** on the stopped result or the blocked Environment plan. You can also find the run in **History → Interruptions → Environment run**.

Dort rechecks confirmed work and checks uncertain installs before continuing. If an installation is still uncertain or a tool version cannot be confirmed, repair or inspect it before proceeding. A changed manifest, profile choice, file or effect can make the original plan impossible to resume. If a script failed or stopped, inspect its attempt under Scripts / History and reconcile its effects before retrying. Dort never silently replays an uncertain script.

```sh
dort --dry-run environment resume
dort environment resume
```

To start over, choose **Review abandon** on the stopped result or blocked review, then confirm **Abandon environment run**. Dort keeps the run record and completed effects. Reopen Environment to review a fresh plan.

```sh
dort --dry-run environment abandon
dort environment abandon
dort environment apply
```

An unfinished environment run must be reconciled or abandoned before replacing it with a new plan. For standalone package installs, use the separate Tools History record and a fresh check. See [Recovery](recovery.md).

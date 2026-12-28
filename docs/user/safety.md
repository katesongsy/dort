# Safety and troubleshooting

Find your visible error or status below. Keep affected files and recovery copies intact while deciding what to do. Dort is experimental, so also keep an independent backup outside the repository before [adopting your first file](first-dotfile.md).

For an explanation of the review model, start with [Review, apply and recovery](reviews.md). For a step-by-step restore or interruption workflow, see [History, backups and recovery](recovery.md).

## Common blockers

| Message or symptom | Meaning | Next step |
| --- | --- | --- |
| Git not found | Git is required for repository and Git workflows | Install Git and put it on PATH |
| HOME not safe | Target is HOME, Dort state or config, the repository, or an overlapping path | Choose another target |
| Existing link or file | Adoption and apply refuse unexpected files | Inspect the path and decide whether to keep, remove, or move it |
| Managed link changed | Another file or link replaced the expected link | Unmanage offers the local or source copy; Delete file requires approval to remove the entry |
| Managed link deleted | The home destination is missing | Unmanage restores a local copy; Delete file keeps it absent. Both remove the mapping and unused repository source |
| Repository source missing | The source copy is unavailable | Keep an existing local copy, or restore the source before using it |
| Unreferenced files | Files in dotfile source folders have no manifest reference | Review each path and delete unwanted files outside Dort |
| Unsafe parent or permissions | A parent is a symlink, is not writable, or belongs to another account | Fix ownership or permissions, or choose another path |
| Package manager not found | Dort found no usable program | Open **Tools → 4 Settings** and set the exact program path |
| Homebrew folder refused | A required folder is missing or has unsafe permissions | Fix the folder or choose another Homebrew prefix |
| npm install location refused | The location cannot be safely written or a package would replace Node or npm | [Choose a writable install location](tools.md#npm-prefix) |
| Newly added secret recipient cannot decrypt | Existing ciphertext still uses old recipients | [Check recipient setup and existing ciphertext](secrets.md#use-a-secret-on-another-machine) |
| Environment run unfinished | Completed or uncertain effects remain | [Review resume or abandon](environment.md#resume-a-stopped-run) |
| Generated file shows local drift | The destination differs from the recorded deployment | [Review replacement or keep the local file](commands-generated.md#update-or-remove-a-generated-mapping) |
| Installation needs attention | No tool is ready to install | Read the reason, fix it, then check again |
| Changes blocked | An earlier operation is unfinished or Dort cannot verify its record | Open **History → Interruptions** to review how to finish, undo, or keep the current files |
| Another Dort process is making changes | Another process holds the write lock | Wait for it to finish, then try again. Dort shows the reported process ID when available. |
| Version differs | The installed version does not match the declaration | Review the declaration or change the package outside Dort |

## Recovery and blocked writes

| What happened | What to do next |
| --- | --- |
| Dort blocked a change | Read the reason before trying again. If Dort names an unfinished operation, open **History → Interruptions** and select its record. For a path or permissions problem, see [Common blockers](#common-blockers). |
| A file write stopped | Open **History → Interruptions** and inspect what changed. Keep the files and backup paths in place. If a generated update, replacement, or recreation stopped, choose **Review generated recovery**. The new file may already be visible. |
| An install stopped or its result is uncertain | Check **Tools → History** and inspect the record. An unresolved install record does not block a later install. Use **Close record** when offered to review a fresh package check. If an environment run stopped, open **Environment run** in **History → Interruptions**. Do not repeat the install until you know what changed. |
| You lost a secret or its key | Follow [Secrets recovery](secrets.md#save-a-recovery-copy). Recover encrypted backups with a matching private key. Treat the recovered readable copy as private. |

A failed or interrupted file write can block later writes. Use **History → Interruptions** or `dort recovery list` to inspect the operation. If you cannot finish or undo it, review the option to keep the current files. This keeps the operation record for later inspection. See [History and recovery](commands-recovery.md#recover-or-undo-an-operation).

Open **History** to undo an eligible file or tool declaration change. To [copy an earlier file](commands-recovery.md#copy-a-backup), select a version in the event's **Saved copies** or search **Backups** (`2`). Reviewing an interrupted generated update checks what happened without replacing the file.

An install can leave packages or other partial changes behind. Closing a record only acknowledges it after a fresh check. For an unfinished environment run, use [the environment recovery steps](commands.md#environment). Dort cannot roll back package installs.

## Approvals

- A **preview** lists proposed effects without writing. `--dry-run` also skips locks, prompts, and package-manager calls.
- **Check manifest** validates declarations and profiles and warns about unreferenced files in dotfile source folders. It leaves files unchanged. Use **Managed** for live links and a package-manager check for installed packages. If **Manifest** offers a package-manager check, that step needs separate approval.
- A **package-manager check** runs the commands you approve. Those commands may read configuration or change caches. Dort keeps check results in memory until you quit or refresh them. Checks do not install packages or apply links.
- **Apply** writes reviewed changes. File **Apply** creates or changes links for the selected scope: the selected mapping or marks on **Managed**, or all active files on **Overview**. **Run environment** can also install tools and prepare separately reviewed on-change script runs. Adoption and secret or generated file deployment have their own approvals.

Review the paths, scope, and effects before approving. For a file summary, choose **Full effects** when offered. Press `End` if the footer says **End Read**. One approval covers one review. Changing destinations, shrinking the terminal below 48×14, or a failed write can require a fresh review. For supported unattended commands, `--yes` replaces the interactive approval. Running a Dort setup script always requires a separate terminal review; `--yes` cannot approve it.

## Sensitive content

Never adopt credentials as ordinary files. Discovery can miss sensitive files. If Dort warns that a file may contain a secret, check it privately. Confirm **Adopt plain text** only if the file is safe to commit. For unattended commands, preview with `--dry-run`, then use `--yes` and `files add --confirm-plain-text` to confirm.

Apply also blocks a destination whose name looks sensitive. If the file contains ordinary text, the review lets you confirm that mapping by ID. For unattended commands, pass `--confirm-sensitive-name ID` for each listed mapping. A destination whose contents look sensitive stays blocked. Adoption checks sensitive-looking source names only inside the repository, so a repository folder under a sensitive-looking ancestor folder does not block every file.

Use [Secrets](secrets.md) to save an encrypted copy. Deployment writes a readable local copy with mode `0600`. Keep it and all private keys out of Git and off the command line.

Review in private. In a wide Files view, selection can display readable file contents automatically. A supported link can show its target's contents. The Git page can show a patch for the selected file, and `dort git diff --patch` prints patch content. Check screenshots and logs before sharing.

## Tool checks and installs

Read the package manager, command, and paths before approving. Queries can run package-manager code, read configuration, and change caches. Installs can change shared files outside the repository. Dort does not sandbox tools, change PATH or runtime configuration, or guarantee that installed tools work.

- **Homebrew** uses the current core formula, not an exact pin. Build and dependency code may run. Dependencies and links on PATH may change. Prefix folders must exist and be writable by you. Dort refuses world-writable folders or folders writable by a group you are not in. It accepts the usual Homebrew admin group if you belong to it.
- **npm** installs an exact package into the selected install location with lifecycle scripts disabled. Dependencies and links can still change. The location must be trusted and writable. Dort supports a user-owned native prefix and verifies the selected runtime before and after installation. Use **Tools → 4 Settings** to choose another location.

## Setup script safety

A reviewed script runs from a private temporary copy of its source and declared inputs, with your normal filesystem and network access. Review the source, literal arguments, prerequisites and paths before approval. Dort limits captured output and execution time. Scripts run with your normal permissions, and reversing their changes is your responsibility. Ctrl-C requests cancellation; a deliberately detached process may survive. Check the actual effects before retrying. See [Run setup scripts](scripts.md#history-and-recovery).

## Terminal and interruption

`q` and `Ctrl-C` wait for active writes to finish. During a script run, Ctrl-C requests cancellation of the script process group. A timeout or forced stop can leave partial effects.

Normal exit restores the terminal. Forced termination may leave it unusable. Run `stty sane`, then reopen the terminal and inspect **History → Interruptions** or `dort recovery list`.

## Where state lives

Dort stores local configuration and records here:

- Configuration: `${XDG_CONFIG_HOME:-$HOME/.config}/dort/`
- State: `${XDG_STATE_HOME:-$HOME/.local/state}/dort/`
- Local records: `state.db` under the state directory. It holds History, Recovery records, tool install records, script attempts and successful change evidence, and backup metadata.
- Repository records: `repositories/<id>/` under the state directory

Run `dort doctor` to check local configuration and history records. If `local.toml` is unreadable, `dort config reset` saves the original beside it and starts with default settings. If `state.db` is damaged, keep saved operation records, close Dort, and move `state.db` and any `state.db-*` files aside. Dort rebuilds history from saved operation records; tool install records saved only in the old database stay there. Use `dort scripts rebuild-history` to re-index saved script attempt records without running scripts.

When upgrading across an incompatible state format, follow [Upgrade and migration](upgrade.md#state-format-changes) before touching the old state directory.

Keep these folders and any backups private. Secret backups are encrypted and use `secret-backups/` under the state directory. Other backups are private but unencrypted. Some file operations keep a backup beside the destination. The result or recovery review names its path.

## Reporting a problem

Include `dort --version`, your host platform and terminal size, the command or TUI path, and the visible error. Include relevant `--dry-run` or read-only output. Remove private paths, tokens, and secrets before sharing. Do not attach state directories or full patches.

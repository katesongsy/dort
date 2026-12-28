# History and recovery commands

[History, backups and recovery guide](recovery.md) · [CLI command reference](commands.md) · [TUI controls](tui.md)

## Browse History

Press `h` or select **History** in the sidebar. History shows changes Dort made on this machine across all repositories, newest first. It also shows failed and unfinished attempts. Previews and checks stay out of the list.

Press `/` to filter loaded events by action, outcome, repository, path, tool name, or event ID. When older events are available, press `F6` to load more. Select an event to see its details on the right. On a narrow screen, press Enter to open the details.

Outcomes say what happened when Dort ran the action. **Partial** means some effects may remain. **Unfinished** means Dort has no final result. History includes earlier recovery records without listing the same action twice. It shows paths and names, not file contents, secret values, or command output.

An event's **Saved copies** list shows the copies Dort recorded. Press `2` for **Backups**, then `F6` to load older copies. Dort checks each copy when you review it.

## Recover or undo an operation

Press `r` outside Scripts / Declared to open **Interruptions** or select it from History (`3`). For an interrupted generated change or conversion, choose its review action above the list. For an unfinished environment run, select its repository and choose **Environment run** (`e`). Package installs have detailed records under **Tools > History**.

When an event offers **Undo** (`b`), review the effects before approving. An action can succeed and still be unavailable to undo later. To inspect an older file without changing the live path, copy a backup instead.

When a generated update or conversion record conflicts with current files, choose **Review archive** (`U` for an update, `C` for a conversion). Archiving keeps the current files and preserves the record. For the normal review-and-finish path, choose **Review generated recovery** (`u`).

If `dort.toml` changed after adding a tool, undo cannot restore the previous manifest. Select the tool under **Tools > Declared tools**, then choose **Remove declaration**. The package stays installed.

For an unfinished or damaged operation, choose **Keep current files** (`l`) in **Interruptions** when offered. Review the warning and saved copy names, enter the exact operation ID, then confirm. This archives the operation record and its saved files without changing Home files, repository files, or settings. Partial changes may remain. The archived operation is no longer available for Undo. Do not delete Dort's state folder to bypass a warning.

## Copy a backup

1. In **History**, select the event and press Enter to focus the details. Use Up or Down to select a row in **Saved copies**. If you do not know the event, open **Backups** (`2`) and press `/` to filter by file or path.
2. Choose **Copy to new path** (`y`). Enter an absolute path or a path starting with `~/`. Use a new filename in an existing folder outside Git folders, Dort's state, configuration, and registered repositories. Avoid managed paths, even when the file is missing.
3. Review the backup and the destination. Approve **Create private copy** to write a file that only you can read or write. Dort refuses existing destinations and paths through symlinks.

Backups can include original files, earlier manifests and templates, previous generated files recorded by Dort, and encrypted secrets. Older copies without verifiable records may be absent. The list shows paths and modification dates, never file contents. A copy does not alter the live file or close an interruption.

Secret copies stay encrypted. To decrypt one, use `age` with an identity that can read the backup. Dort's local identity is `age-identity.txt` in its configuration folder. Set `umask 077` and decrypt to a new filename in a private directory. Keep the identity and the decrypted file private.

## Compare or restore a backup

1. Select an original file's saved copy in **History** or **Backups**.
2. Choose **View diff** (`d`). The review shows changes between the saved and current contents.
3. To replace the file shown in the review, approve **Restore this version** (`y`). Dort saves the current contents as a new copy before restoring the selected version.

Restore compares an ordinary text file in your home folder or the repository file behind a verified Dort-managed live link. For a live link, the review names the Home link, the repository file to replace, and other Home paths mapped to that source. The restore changes the repository file only. Other live links to that source see the restored contents. The Home links, `dort.toml`, and Git index stay unchanged.

The file and Dort state must be on the same supported filesystem. Dort refuses pinned links, generated files, links that do not match their mapping, and files that changed after review. Use **Copy to new path** for other backup types, including encrypted secrets.

## Automatic backup retention

Dort keeps the five newest verified backups of each original, plus every backup saved in the last 90 days. It can remove older copies after you approve a manifest edit, template change, or secret write. It checks at most once a day. Opening Recovery, exporting a backup, and previewing a change leave backups in place.

Cleanup covers verified previous manifests in registered repositories and template and encrypted secret backups that record the original and confirm the change finished. Dort keeps older template and encrypted secret backups without those records. It also keeps backups for operation history and Undo, generated file records, Git pins, and manifest repairs.

Use **Copy to new path** to keep a version outside automatic cleanup.

History records and tool install records older than 90 days are removed in batches on later writes. Forgetting a registration leaves its repository state folder, operation records, and backups in place. Unmanaging a file leaves its operation record and saved copies available for Undo and retention.

## Command reference

```sh
dort history
dort history --all
dort history --search editor
dort history EVENT_ID
dort --json history --backup COPY_ID
dort backups diff COPY_ID
dort backups restore COPY_ID --dry-run
dort backups restore COPY_ID
dort --json recovery list
dort recovery list --verify
```

`history` lists recent local events and their outcomes. `--search` finds matches of at least three characters across saved events. Add `--all` to list every match. In History and Backups, press `/`, enter your search, then press Enter. Press F6 to load older matches or Delete to clear the search.

Use `--all` without a search to list all saved events. Add an event ID for its saved copy IDs and locations. `--backup` lists events for a saved copy ID, even when the copy is unavailable. `--json` includes event IDs, outcomes, and saved copy availability. `backups diff` shows the differences without changing files. `backups restore` requires approval. `recovery list` shows recent recovery records and whether writes are blocked. Use `--all` to include earlier records or `--verify` to check every saved record against the files on disk.

```sh
dort rollback REPOSITORY_ID OPERATION_ID --dry-run
dort rollback REPOSITORY_ID OPERATION_ID

dort recovery resume REPOSITORY_ID OPERATION_ID --dry-run
dort recovery abandon REPOSITORY_ID OPERATION_ID --dry-run
dort recovery resolve REPOSITORY_ID OPERATION_ID --dry-run
dort recovery resolve REPOSITORY_ID OPERATION_ID
dort recovery archive-generated update --dry-run
dort recovery archive-generated update
```

- `rollback`: reverse an unchanged file or declaration operation, or restore an interrupted pin change.
- `resume`: continue an intact repository setup.
- `abandon`: mark an incomplete setup abandoned. It keeps any published repository and registration.
- `resolve`: keep current files and archive an unfinished or damaged operation after review. For unattended commands, review with `--dry-run`, then pass `--yes --confirm-operation OPERATION_ID`. `--yes` alone does not approve.
- `archive-generated`: keep current files and archive a pending generated update or conversion after review. Use the same `--dry-run` and `--confirm-operation OPERATION_ID` checks.

For an interrupted generated update, replacement or recreation, open **History → Interruptions** and choose **Review generated recovery** (`u`), or run:

```sh
dort recovery recover-update --dry-run
dort recovery recover-update
```

The new file may already be at the destination. Recovery checks the destination, private path and deployment record before closing the action. It never publishes a staged file. After a successful recreation the private file is absent. If recovery stops, keep any files and check the reported paths. If the destination folder moved, use the reported private folder device and inode to identify it. If you cannot reconcile the destination, template, and record, archive the pending operation with `dort recovery archive-generated update` or `dort recovery archive-generated conversion`. Review with `--dry-run`, then pass `--yes --confirm-operation OPERATION_ID`. Dort blocks other writes across all repositories until recovery finishes.

If a link-to-generated conversion was interrupted, review its conversion recovery in the TUI or use:

```sh
dort recovery recover-conversion --dry-run
dort recovery recover-conversion
```

To rebuild the saved copies list from verified records without changing saved file bytes, use `dort backups repair`. This command requires neither repository selection nor dry run.

Recovery checks current files and refuses changed state. It never runs automatically. An unresolved or damaged record can block new writes until you inspect it and either finish it, undo it, or keep the current files.

For state database changes and keeping an older state directory safely, see [Upgrade and migration](upgrade.md#state-format-changes).

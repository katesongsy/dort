# History and recovery commands

[User guide](README.md) · [Command reference](commands.md)

## Browse History

Press `h` or select **History** in the sidebar. History shows changes Dort made on this machine across all repositories, newest first. It also shows failed and unfinished attempts. Previews and checks stay out of the list.

Press `/` to filter by action, outcome, repository, path, tool name, or event ID. Press Enter for details.

Outcomes say what happened when Dort ran the action. **Partial** means some effects may remain. **Unfinished** means Dort has no final result. History includes earlier recovery records without listing the same action twice. It shows paths and names, not file contents, secret values, or command output.

An event's **Saved copies** list shows which copies are available. History keeps the event and lists its saved copy as unavailable if that copy expires.

## Recover or undo an operation

Press `r` to open **Interruptions** or select it from History (`2`). For an interrupted generated change or conversion, choose its review action above the list. For an unfinished environment run, select its repository and choose **Environment run** (`e`). Package installs have detailed records under **Tools > History**.

When an event offers **Undo** (`b`), review the effects before approving. An action can succeed and still be unavailable to undo later. To inspect an older file without changing the live path, copy a backup instead.

If `dort.toml` changed after adding a tool, undo cannot restore the previous manifest. Select the tool under **Tools > Declared tools**, then choose **Remove declaration**. The package stays installed.

## Copy a backup

1. In **History**, select the event and press Enter. Use Up or Down to select an available row in **Saved copies**.
2. Choose **Copy to new path** (`y`). Enter an absolute path or a path starting with `~/`. Use a new filename in an existing folder outside Git folders, Dort's state, configuration, and registered repositories. Avoid managed paths, even when the file is missing.
3. Review the backup and the destination. Approve **Create private copy** to write a file that only you can read or write. Dort refuses existing destinations and paths through symlinks.

If you do not know the event or the copy has no event, choose **Find a saved copy** (`v`) in the History list. Press `/` to filter by file or path. Press Esc to return to History. Choose **Rebuild saved-copy list** (`R`) if you need to check the backup folders again.

Backups can include original files, earlier manifests and templates, previous generated files recorded by Dort, and encrypted secrets. Older copies without verifiable records may be absent. The list shows paths and modification dates, never file contents. A copy does not alter the live file or close an interruption.

Secret copies stay encrypted. To decrypt one, use `age` with an identity that can read the backup. Dort's local identity is `age-identity.txt` in its configuration folder. Set `umask 077` and decrypt to a new filename in a private directory. Keep the identity and the decrypted file private.

## Automatic backup retention

Dort keeps the five newest verified backups of each original, plus every backup saved in the last 90 days. It can remove older copies after you approve a manifest edit, template change, or secret write. It checks at most once a day. Opening Recovery, exporting a backup, and previewing a change leave backups in place.

Cleanup covers verified previous manifests in registered repositories and template and encrypted secret backups that record the original and confirm the change finished. Dort keeps older template and encrypted secret backups without those records. It also keeps backups for operation history and Undo, generated file records, Git pins, and manifest repairs.

Use **Copy to new path** to keep a version outside automatic cleanup. If a backup folder is too large to scan, Dort reports it when you rebuild the list.

## Command reference

```sh
dort history
dort history --search editor
dort history EVENT_ID
dort --json history --backup COPY_ID
dort --json recovery list
```

`history` lists local events and their outcomes. Add an event ID for its saved copy IDs and locations. `--backup` lists events for a saved copy ID, even when the copy is unavailable. `--json` includes event IDs, outcomes, and saved copy availability. `recovery list` shows recovery records and whether writes are blocked. Both commands are read-only.

```sh
dort rollback REPOSITORY_ID OPERATION_ID --dry-run
dort rollback REPOSITORY_ID OPERATION_ID

dort recovery resume REPOSITORY_ID OPERATION_ID --dry-run
dort recovery abandon REPOSITORY_ID OPERATION_ID --dry-run
```

- `rollback`: reverse an unchanged file or declaration operation, or restore an interrupted pin change.
- `resume`: continue an intact repository setup.
- `abandon`: mark an incomplete setup abandoned. It keeps any published repository and registration.

For an interrupted generated update, replacement or recreation, open **Recovery** and choose **Review generated recovery** (`u`), or run:

```sh
dort recovery recover-update --dry-run
dort recovery recover-update
```

The new file may already be at the destination. Recovery checks the destination, private path and deployment record before closing the action. It never publishes a staged file. After a successful recreation the private file is absent. If recovery stops, keep any files and check the reported paths. If the destination folder moved, use the reported private folder device and inode to identify it. Dort blocks other writes across all repositories until recovery finishes.

Recovery checks current files and refuses changed state. It never runs automatically. An unresolved or damaged record can block new writes until you inspect it.

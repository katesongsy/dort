# Recovery and history

Inspect every local operation record and act on an interrupted one. Recovery is explicit: nothing replays on startup.

## Sub-features

- **History** (`h` or `1`): earlier actions, their outcomes, and their recorded saved copies.
- **Backups** (`2`): search saved copies across events and find unlinked copies.
- **Interruptions** (`3`): unfinished work and damaged records across repositories.
- **Details** (`Enter`): one record's effects and state. In a wide split, `Tab` moves focus between the list and details without changing the selected record.
- **`F5` refresh**: after a failure, choose Done and refresh the read. It never replays an approval.
- **Undo** (`b`): reverse an unchanged file or declaration operation. Refuses changed state.
- **Resume**: continue an intact repository setup.
- **Abandon**: mark an incomplete setup abandoned. Keeps any published repository and registration.
- **Keep current files** (`k`): review and archive an unfinished or damaged operation without changing files. Requires the exact operation ID.
- **Review archive** (`U` for update, `C` for conversion): keep current files and archive a pending generated operation after a conflict.
- **Dismiss warning** (`d`): remove the session write warning from Recovery after reviewing a failed write or install.

## How to get to it (user POV)

Press `h` to open History or `r` to open Interruptions. Use `1` for History, `2` for Backups, and `3` for Interruptions. In History and Backups, press `/`, enter at least three characters, then press `Enter`. Press `Esc` to cancel the draft, `F6` to load older matches, or `Delete` to clear the search.

CLI:

```sh
dort history
dort --json history --search editor
dort --json history --backup COPY_ID
dort backups diff COPY_ID
dort backups restore COPY_ID --dry-run
dort backups repair
dort --json recovery list
dort rollback REPOSITORY_ID OPERATION_ID --dry-run
dort recovery resume REPOSITORY_ID OPERATION_ID --dry-run
dort recovery abandon REPOSITORY_ID OPERATION_ID --dry-run
dort recovery resolve REPOSITORY_ID OPERATION_ID --dry-run
dort recovery archive-generated update --dry-run
dort --yes recovery resolve REPOSITORY_ID OPERATION_ID --confirm-operation OPERATION_ID
```

## Driving it with harness

Run `python3 scripts/test-terminal.py --history-copies` for the compact and wide copy journey and the live-link restore. The restore review names the Home link, the repository file, and the other mapped Home path. The test restores the file, restores the newly saved checkout bytes, and verifies that both links and `dort.toml` stay unchanged.

To capture separate frames, use a fresh run with a completed setup and one adopted file (`.history-proof`):

```sh
python3 .pi/skills/verify-dort/drive.py tui my-proof --label history \
  "wait:loaded." "send:'f'" "wait:Managed" "send:'h'" "wait:OUTCOME" \
  "resize:24x110" "send:'/.history-proof\r'" "wait:Event details" \
  "wait:Saved copies" "wait:Original file" "wait:Previous manifest" "snap:event-copies" \
  "send:'\r'" "wait:Event details [Active]" "click:Original file" "send:'y'" "wait:New file path" \
  "send:'~/history-copy\r'" "wait:Copy original file" "snap:copy-review" \
  "send:'\x1b[F'" "wait:Create private copy" "send:'y'" \
  "wait:Private copy created" "snap:copy-result"
python3 .pi/skills/verify-dort/drive.py cli my-proof --label history -- --json history
```

Check that the new file contains the pre-adoption bytes, has mode `0600`, and leaves the adopted path as a symlink. Dismiss the result. Press `2` for **Backups** and search for the adopted path with `/` and `Enter`. Press `3` for **Interruptions** and `1` for **History**.

Run `cargo test -p dort history_and_backups_search_match_unloaded_rows_and_reset_the_cursor` to seed more than a page of results and verify that both searches find unloaded rows.

Rolling back the adoption from `files.md`:

```sh
eval "$(python3 /abs/path/to/repo/.pi/skills/verify-dort/drive.py env my-proof)"
dort --json recovery list
dort rollback <REPOSITORY_ID> <OPERATION_ID> --dry-run
```

## Automatic backup retention

Run the disposable CLI fixture and the fixed-clock retention tests:

```sh
cargo test -p dort --test write_cli approved_template_write_retires_old_backups
cargo test -p dort-core --lib backups::retention
cargo test -p dort-core --test backups catalog_imports_a_backup_folder_past_the_old_listing_limit
```

The CLI fixture shows that history and a template preview keep all old backups. An approved template write keeps the five newest verified manifest backups and leaves the unfinished copy and adoption history intact. A second write that day does not repeat cleanup.

## Repair an incomplete saved copies list

In a disposable run, warm Backups and create a private `manifest-repairs/<64-digit ID>/before.toml` under `$XDG_STATE_HOME/dort`. Write `writing` to `backup-index-pending` in that state folder. Reopen Backups and check for **List may be incomplete**. Run `dort --json backups repair`, then reopen Backups and check that **Manifest repaired** appears. Compare the saved file before and after repair; its bytes must stay the same.

Run `cargo test -p dort-core --lib backups::work` to exercise killed writers and bounded replay.

## Observable end state

- `history` lists operations with type, state and status. Two succeeded events are expected after `new` and an adoption. Run `history EVENT_ID` to check one record. After an indexed backup is removed in the disposable home, that event still links to the backup and shows it as unavailable.
- `r` opens Interruptions. Completed setup appears in History with no undo action.
- A succeeded file change offers Undo when the live state still matches. Its recorded outcome stays the same when Undo is unavailable.
- A guarded review shows `y` only after its effects reach the bottom of the pane. `Enter` opens a review and never approves.
- A rollback that succeeds removes the mapping and restores the destination; a rollback over changed state exits nonzero with a diagnosis and touches nothing.
- `Blocked writes: 0` after a clean teardown is the signal that nothing is left to resolve.
- Resolving a record moves its operation folder from `repositories/<id>/transactions/<id>` to `repositories/<id>/discarded/<id>` and leaves the reviewed Home and repository files unchanged.
- The write warning stays on every tab until you dismiss it from Recovery > Interruptions.

## Gotchas

- **Changed state blocks rollback.** Editing the linked file or the manifest after the operation makes it refuse. That refusal is the correct behaviour to prove, not a bug.
- **An unresolved record blocks new writes.** A blocked operation names its repository and action; open Recovery.
- **Keep current files needs the exact operation ID.** `--yes` alone is refused; pass `--confirm-operation OPERATION_ID` after `--dry-run`.
- **`F5` after a failed write only refreshes.** Open Recovery with `r` and choose the action again.
- **Abandon keeps the repository and registration.** It is not a cleanup.
- **`--dry-run` on every recovery verb** prints the diagnosis without changing anything. Use it first, and keep its output as evidence.
- **Records are per state directory.** A run with its own `XDG_STATE_HOME` sees only its own history.

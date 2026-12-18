# Recovery and history

Inspect every local operation record and act on an interrupted one. Recovery is explicit: nothing replays on startup.

## Sub-features

- **Interruptions** (`1`): unfinished work and damaged records across repositories.
- **History** (`H` or `2`): earlier actions and their outcomes.
- **Backups** (`3`): review a private copy at a new path. See the backup check in [Verify Dort](../SKILL.md).
- **Details** (`Enter`): one record's effects and state. In a wide split, `Tab` moves focus between the list and details without changing the selected record.
- **`R` retry**: after a failure, retries a read or asks for a fresh preview. It never replays an approval.
- **Undo** (`b`): reverse an unchanged file or declaration operation. Refuses changed state.
- **Resume**: continue an intact repository setup.
- **Abandon**: mark an incomplete setup abandoned. Keeps any published repository and registration.

## How to get to it (user POV)

Press `H` to open History or `r` to open Interruptions. Press `1`, `2`, or `3` to switch views. Press `/` to edit the filter. Digits enter filter text until you press `Enter` or `Esc`. Press `Enter` outside the filter for details.

CLI:

```sh
dort history
dort --json history --search editor
dort --json history --backup COPY_ID
dort --json history --rebuild-backups
dort --json recovery list
dort rollback REPOSITORY_ID OPERATION_ID --dry-run
dort recovery resume REPOSITORY_ID OPERATION_ID --dry-run
dort recovery abandon REPOSITORY_ID OPERATION_ID --dry-run
```

## Driving it with harness

Use a fresh run with a completed setup and one adopted file (`.history-proof`):
```sh
python3 .pi/skills/verify-dort/drive.py tui my-proof --label history \
  "wait:loaded." "send:'H'" "wait:OUTCOME" "send:'/.history-proof\r'" \
  "send:'\r'" "wait:View saved copies" "snap:event-details" \
  "send:'v'" "wait:2 linked saved copies" "snap:linked-copies" \
  "send:'/Original file\r'" "send:'\r'" "wait:View linked history" \
  "send:'v'" "wait:1 linked event" "snap:linked-history"
python3 .pi/skills/verify-dort/drive.py cli my-proof --label history -- --json history
```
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

## Observable end state

- `history` lists operations with type, state and status. Two succeeded events are expected after `new` and an adoption. Run `history EVENT_ID` to check one record. After an indexed backup is removed in the disposable home, that event still links to the backup and shows it as unavailable.
- Recovery opens on Interruptions. Completed setup appears in History with no undo action.
- A succeeded file change offers Undo when the live state still matches. Its recorded outcome stays the same when Undo is unavailable.
- A guarded review shows `y` only after its effects reach the bottom of the pane. `Enter` opens a review and never approves.
- A rollback that succeeds removes the mapping and restores the destination; a rollback over changed state exits nonzero with a diagnosis and touches nothing.
- `Blocked writes: 0` after a clean teardown is the signal that nothing is left to resolve.

## Gotchas

- **Changed state blocks rollback.** Editing the linked file or the manifest after the operation makes it refuse. That refusal is the correct behaviour to prove, not a bug.
- **An unresolved record blocks new writes.** A blocked operation names its repository and action; open Recovery.
- **`R` after a failed write only refreshes.** Open Recovery with `r` and choose the action again.
- **Abandon keeps the repository and registration.** It is not a cleanup.
- **`--dry-run` on every recovery verb** prints the diagnosis without changing anything. Use it first, and keep its output as evidence.
- **Records are per state directory.** A run with its own `XDG_STATE_HOME` sees only its own history.

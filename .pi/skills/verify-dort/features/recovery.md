# Recovery and history

Inspect every local operation record and act on an interrupted one. Recovery is explicit: nothing replays on startup.

## Sub-features

- **Interruptions** (`1`): unfinished work and damaged records across repositories.
- **History** (`2`): earlier operations and undo availability.
- **Backups** (`3`): review a private copy at a new path. See the backup check in [Verify Dort](../SKILL.md).
- **Details** (`Enter`): one record's effects and state. In a wide split, `Tab` moves focus between the list and details without changing the selected record.
- **`R` retry**: after a failure, retries a read or asks for a fresh preview. It never replays an approval.
- **Undo** (`b`): reverse an unchanged file or declaration operation. Refuses changed state.
- **Resume**: continue an intact repository setup.
- **Abandon**: mark an incomplete setup abandoned. Keeps any published repository and registration.

## How to get to it (user POV)

Press `r` to open Recovery on Interruptions. Press `1`, `2`, or `3` to switch views. Press `/` to edit the filter. Digits enter filter text until you press `Enter` or `Esc`. Press `Enter` outside the filter for details.

CLI:

```sh
dort history
dort --json recovery list
dort rollback REPOSITORY_ID OPERATION_ID --dry-run
dort recovery resume REPOSITORY_ID OPERATION_ID --dry-run
dort recovery abandon REPOSITORY_ID OPERATION_ID --dry-run
```

## Driving it with harness

Use a fresh run with a completed setup:

```sh
python3 .pi/skills/verify-dort/drive.py tui my-proof --label recovery \
  "wait:loaded." "send:'r'" "wait:Recovery / Interruptions" "snap:recovery" \
  "send:'3'" "wait:saved copies shown" "snap:backups" \
  "send:'2'" "wait:UNDO" "send:'/123'" "wait:Filter operations [123" "snap:digit-filter" \
  "send:'\r'" "send:'\x1b[3~'" "send:'\r'" "wait:Operation details" \
  "wait:Recovery options" "snap:operation-details" "send:'1'" "wait:Recovery / Interruptions"
python3 .pi/skills/verify-dort/drive.py cli my-proof --label history -- history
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
cargo test -p dort-core --test backups catalog_warns_before_a_backup_folder
```

The CLI fixture shows that history and a template preview keep all old backups. An approved template write keeps the five newest verified manifest backups and leaves the unfinished copy and adoption history intact. A second write that day does not repeat cleanup.

## Observable end state

- `history` lists operations with type, state and status. A completed `Repository setup` and a completed file operation are the expected pair after `new` plus an adoption.
- Recovery opens on Interruptions. Completed setup appears in History with no undo action.
- A completed file change shows `Available` until the files change. Check for `Blocked` and a reason after a newer edit.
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

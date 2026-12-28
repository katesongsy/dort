# History, backups and recovery

When a reviewed change fails or you want an earlier file back, start by finding out what actually happened. Dort keeps local records of operations and, for supported changes, saved copies.

## Identify your situation

| Situation | Where to start |
| --- | --- |
| I want an earlier version of a normal file | History or Backups |
| A file operation stopped unexpectedly | History / Interruptions |
| An environment run stopped | Environment → Review resume, or History → Interruptions → Environment run |
| A package install failed or its result is uncertain | Tools → History |
| A generated file operation stopped | History → Interruptions → Review generated recovery |
| A secret or age identity is missing | Secrets recovery |

Do not delete the state folder, move recovery copies away or repeat an uncertain operation just to unblock it.

## Read History

Open **History**, select an event and look at its outcome. The list includes local changes across repositories and failed or unfinished attempts. **Partial** indicates that some effects may remain. **Unfinished** means the result is not yet established.

The event details identify saved copies. History and Backups can be filtered by file, path, action or other recorded metadata. Checks and previews are not listed as write events. Records show paths and names rather than contents.

## Restore or copy a file

If you want to inspect an older version without affecting your setup, choose the saved copy in History or Backups and **Copy to new path**. Choose a new filename in an existing private folder outside Git, registered repos, managed paths and Dort config/state. Dort checks the copy and destination before creating it. This leaves the live target unchanged.

For eligible ordinary text files, choose **View diff** and review **Restore this version**. Dort saves the current contents before replacing them. Restoring the source of a verified live link affects other links to that source; the review explains this. Pinned links, generated files and encrypted backups have separate constraints, so use a private copy or the appropriate restore workflow when a direct restore is unavailable.

## Resolve an interruption

Open History with `h`, then choose Interruptions (`3`) and select the named operation. Review current files, saved copies and the intended effects. Choose a supported resume, undo or resolution only when you understand the resulting state.

A generated recovery check reconciles what happened and does not create or replace the generated file. If the operation can no longer be reconciled, Dort may offer keeping current files and archiving the record. An archived operation is no longer available for Undo; it preserves existing partial effects, so review it carefully.

A stopped environment can be [resumed or abandoned](environment.md#resume-a-stopped-run). A standalone tool installation has its own record, which can be closed after a fresh approved query. Dort cannot roll back packages. For a failed or interrupted script, open **Scripts → History** and follow [script recovery](scripts.md#history-and-recovery).

## Backups and retention

Ordinary saved copies are private but unencrypted. Secret backups are encrypted; recover them with a matching age private identity. Copy important recovery files to another secure location before relying on long-term retention.

The existing retention rule keeps five newest verified backups of each original plus all copies from the past 90 days, with protected categories and additional conditions. See the exact [retention and command reference](commands-recovery.md#automatic-backup-retention). Retention is not a substitute for an independent backup strategy.

## Command-line recovery

```sh
dort history
dort recovery list
dort recovery list --verify
dort backups diff COPY_ID
dort backups restore COPY_ID --dry-run
```

Replace the IDs with ones from History or Recovery. See [History and recovery commands](commands-recovery.md) for exact resolve, rollback, archive and restore options. Recovery is explicit and never runs automatically on startup.

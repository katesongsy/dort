# Review, apply and recovery

Dort is designed around explicit, inspectable actions. Adding a declaration generally changes only your desired setup. A separate review shows what will change on the machine before you approve it.

```text
Describe → Check → Review → Approve → Verify
             │                         │
             └── fix blockers          └── recover if interrupted
```

## Know which action you are approving

| Action | What happens |
| --- | --- |
| Manifest check | Validates declarations and warns about unreferenced sources |
| Review run | Shows the exact script, arguments and inputs before execution |
| Check installed / Check environment | Runs approved package-manager queries and collects observations |
| Preview or dry run | Presents a plan without performing the planned write |
| File Apply | Creates or changes ordinary active links within the reviewed scope |
| Run environment | May install missing tools and apply ordinary links, then prepare separate reviews for pending on-change scripts |
| Adopt | Copies a regular home file into the repository, records the mapping and links it |
| Deploy generated / secret | Writes a reviewed regular file |
| Activate incoming | Changes pinned links to the approved Git commit |

Package-manager queries may run provider code, read configuration or change caches. They require approval even though they do not install packages.

## Read a review

Check the repository, profile selection, proposed paths, packages and exact effects. A compact file review may offer Full effects. Scroll to the end when the footer asks you to. Confirm once to approve that particular plan; Escape cancels an unapproved review.

Editing a draft, changing targets or changing the environment after review can invalidate approval. If Dort asks for another review, examine the new proposal instead of assuming the first one still applies.

In the CLI, `--dry-run` skips writes, locks, prompts and package-manager calls. A later actual command constructs a new review. Non-interactive writes and queries require `--yes`, and some consequential actions have additional confirmation flags. Setup script execution and reconciliation require an interactive terminal review.

## When an operation fails

Dort records its local actions and preserves recovery information for supported writes. An interrupted or failed operation may have already changed files or installed packages.

- Check the displayed result and inspect History or Recovery before repeating a failed operation.
- For a stopped environment run, review Resume. Dort rechecks completed and uncertain work before continuing.
- For file recovery, inspect the recorded copies and current paths. A restore or undo is only offered when it is supported and the relevant state can be verified.
- Package-manager actions and arbitrary script effects cannot be rolled back by Dort. [Recover a stopped script](scripts.md#history-and-recovery).

There is no automatic replay at startup. Do not remove state records just to bypass a blocker.

See [History, backups and recovery](recovery.md) and [common problems](safety.md#common-blockers).

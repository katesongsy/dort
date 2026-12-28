# Update pinned files from Git

Keep your machines in sync by committing and pushing intended environment changes, then choosing when they take effect. There are two different update paths.

## Choose your update workflow

| Link type | How to update | What changes |
| --- | --- | --- |
| Live | Use your ordinary Git workflow | Checkout and linked contents can change immediately |
| Pinned | Check incoming and approve activation in Dort | Pinned copies change; checkout stays in place |

A live link reads from the checkout. Local edits, branch switches, and `git pull` can change what you use immediately. A pinned link stays at its approved commit until you change it in Dort.

Use Git outside Dort to stage, commit, and push your changes. On another computer, use Dort to decide when those changes reach your pinned files.

## Update live links

On the machine where you edit configuration, edit the repository source, inspect the Git diff and commit and push the intended change. On another machine, inspect local Git status and pull/merge through your normal Git workflow if appropriate. Review uncommitted files and resolve conflicts before integrating. Any live home links see changes to their source immediately.

If a pushed manifest changes tool declarations or adds/removes mappings, inspect and review the local environment separately. Pulling does not install tools, reconcile profile selections or deploy secrets/generated files.

## Pin a live link

Use a live link if an app needs to edit the source. Dort keeps pinned copies read-only.

1. Apply your file mapping as a live link and commit its source. The checkout source must match the committed content and executable bit.
2. Open **Files / Managed**, select the live link, and choose **Pin version** (`p`). Or run `dort files pin ID`.
3. Review and approve the link change. The first pin uses `HEAD`. Other pins in the same repository use the group's existing commit.

To pin several live links, mark them with Space and press `p` (Pin marked). One review lists the commit and every marked file. Correct any blocked file or unmark it before reviewing again.

Use the file details or `dort files list` to distinguish live and pinned links. Run `dort files pins` to see the active commit and check all pins, including inactive ones.

## Switch a pin back to live

In **Files / Managed**, select the pinned file and choose **Switch to live** (`s`). Or run `dort files unpin ID`. Review the switch and approve it. The link uses your checkout file immediately. Other pins stay at their approved version.

## Check incoming and activate a commit

1. Open **Git** (`g`) and choose **Check incoming** (`i`). Leave the remote and branch blank to use the checkout's upstream. Without an upstream, Dort uses `origin` and the current branch, or `main` for a detached checkout. You can choose a configured remote, an absolute local Git path, a credential-free HTTPS URL, or an SSH remote.
2. Press `Tab` to enter a different remote or branch. Review and approve the fetch. Dort writes to a private inbox. The checkout, index, branch references, and Home files stay in place.
3. If a new version is available, read the path list and the pinned link changes. Approve activation separately. `Esc` leaves your current version in use. For a long review, use `End` and wait for the approval action before pressing `y`.

The CLI uses two commands:

```sh
dort git incoming --remote origin --branch main
dort git activate FULL_COMMIT_ID
```

Copy the full commit ID from the incoming review. Use `--dry-run` to preview either command without writing or fetching. Non-interactive writes require `--yes` on each command. Activation uses the exact commit even if the remote branch moves again. It changes pinned links only. Paths in the review may include tool or secret declarations. Sync never installs tools, deploys secrets, or displays file bodies.

## Fetch from a private SSH repository

Load your key in your SSH agent with `ssh-add`. Verify the server's host key and add it to `~/.ssh/known_hosts` outside Dort first. Start Dort from a terminal that can access your agent. For **Check incoming**, select your configured SSH remote or enter a source such as `git@example.com:owner/repo.git`.

Dort uses system OpenSSH and your agent. It stores no credentials and does not accept unknown hosts. Use the real server name rather than a name defined only in your SSH config.

## Restore a previous version

Open **Git** and choose **Versions** (`v`). Use **Load older** (`F4`) for earlier commits. Choose a commit to check its saved copies and review the restore. Dort needs a saved copy for each current pin. The checkout and live links stay unchanged.

In the CLI, run `dort git versions`, then `dort git restore-version FULL_COMMIT_ID`.

## Clean up old versions

Open **Git** and choose **Clean up old versions** (`x`), or run `dort git cleanup-versions`. Review the copies Dort will permanently delete. Dort keeps the active version and the most recently used version you can still restore. It preserves anything an interrupted operation might need by blocking cleanup until Recovery finishes.

You can fetch deleted Git commits again if the remote still has them. Cleanup does not publish, delete, or switch Git branches.

## Fix a blocked pin

- **Home link changed.** Move the unexpected file or link aside. Select the pinned row and choose **Repair pin** (`p`), or run `dort files repair-pin ID`. Repair restores a missing link and never replaces an unrelated file.
- **Pin no longer matches its mapping.** Restore its original ID, source and Home path. Broken or missing retained files never fall back to checkout content. Restore Dort's private state from a trusted backup.
- **Incoming history or source is invalid.** Check the correct branch or restore the missing source upstream. Dort refuses rewinds, divergent history, external content filters, and unsupported Git settings. Dort never runs Git hooks.
- **Activation stopped partway through.** Open **History → Interruptions** and review the interrupted pin operation. On the CLI, use `dort recovery list` and `dort recovery rollback REPOSITORY_ID OPERATION_ID`. Recovery restores the previous links if the observed files still match.

Keep Dort's private state on the same filesystem as the pinned links. Keep a backup of that state. Dort cleans up copies only when you approve it. Pin destinations must use ASCII paths. Sync requires full Git history. Use the main checkout for sync. Do not use an older Dort binary to write against pin state.

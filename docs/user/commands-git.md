# Git commands

[Daily Git sync guide](sync.md) · [CLI command reference](commands.md) · [TUI controls](tui.md)

Git remains responsible for staging, committing, pushing and ordinary branch operations. Dort shows Git status and provides a separate, reviewed pinned-file workflow.

Open **Git** (`g`) to see staged, unstaged, and untracked changes. Select a file to see its details below the patch on the right. On a narrow screen, press `Enter` to open the reader. If a file has both staged and unstaged changes, the patch shows both.

If Lazygit is on your PATH when Dort starts, Git Status offers `l` (**Open Lazygit**). Press `l` to open the selected repository. Use Lazygit to stage, commit, or push with your normal Git settings. Quit Lazygit to return to an updated Status page.

```sh
dort --repo PATH git status
dort --repo PATH git diff
dort --repo PATH git diff --staged
dort --repo PATH git diff --patch
```

Status and diff list paths by default. `--patch` prints escaped content and may expose secrets. Review privately. These commands use no network, hooks or writes.

```sh
dort files pin ID
dort files unpin ID
dort files pins
dort files repair-pin ID
dort git incoming --remote REMOTE --branch BRANCH
dort git activate FULL_COMMIT_ID
dort git versions
dort git versions --before FULL_COMMIT_ID
dort git restore-version FULL_COMMIT_ID
dort git cleanup-versions
```

[Review updates to pinned files](sync.md). Fetch and activation require separate approvals.

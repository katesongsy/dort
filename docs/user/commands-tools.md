# Tool commands

[User guide](README.md) · [Command reference](commands.md)

Tools has three tabs: **1 Declared**, **2 Installed**, **3 History**.

## Declared tools

`Enter` opens details. Actions:

- `c` Check installed: review detected package-manager queries, then run once.
- `m` Check manifest file: enter its absolute path and review the check. The result does not change the selected repository or enable installs.
- `i` Install missing: review one eligible set, then install serially.
- `a` Add declaration, `e` Edit declaration, `d` Remove declaration.
- `s` Tool settings, only when detection needs paths.

Status is Installed, Missing, Version differs, Couldn't check or Needs attention. Installed means the package manager reports the package. Proving the command runs is a separate check.

**Declared tools** also shows results from **Check environment** for the selected repository and profiles. Use **Check installed** to refresh them. After an install, check again before another install. Installs stop on the first failure. Earlier effects stay; there is no rollback.

## Installed packages

`2` opens the current package inventory. `F5` Check installed prepares a fresh query. `/` filters the display. `Enter` opens package details. `a` starts a declaration with the package name as the Tool ID and Command name. Edit either field if needed. Saving returns to Installed.

The result needs no repository or tool declaration. Query approval is separate from declaration approval.

## Installation history

`3` lists install records. `Enter` opens details. `x` prepares closure of an unresolved record. `F5` refreshes the records. **Close record** runs a fresh query and acknowledges the record without retrying the install. An unresolved record does not block a later install. Records older than 90 days are removed. Retry and repair stay manual.

## Tool settings

Use settings only when detection cannot find the right program or folder. Enter exact paths for:

- The package-manager program.
- Extra program search directories.
- npm: Node's npm CLI and global prefix.

Saved settings stay on this host and apply to the selected repository and tool. npm settings apply to tools that share the selected Node runtime. Saving paths does not run a package manager.

## CLI

```sh
dort tools inspect --dry-run
dort tools inspect
dort --yes --json tools inspect

dort tools check --dry-run
dort tools check
dort tools install-missing

dort tools declare --declaration '{"id":"rg","binary":"rg","install":{"provider":"brew","package":"ripgrep"}}'
dort tools edit --declaration '{"id":"rg","binary":"rg","install":{"provider":"brew","package":"ripgrep"}}'
dort tools remove rg --dry-run
dort tools remove rg

dort tools attempts
dort tools attempts --id RECORD_ID
dort tools attempts --before RECORD_ID
dort tools attempts --all
dort tools close-attempt RECORD_ID --dry-run
dort tools close-attempt RECORD_ID --provider brew \
  --executable /opt/homebrew/bin/brew \
  --search-dir /opt/homebrew/bin \
  --prefix /opt/homebrew
```

`provider` names the package manager: `brew` for Homebrew or `npm` for npm.

Check and install accept `--manifest PATH`, `--repo PATH`, repeated `--profile NAME`, and optional per-tool paths:

```sh
dort tools check --program node=/path/to/node
dort tools check --npm-cli node=/path/to/npm-cli.js --npm-prefix node=/path/to/global
```

Declaration JSON is one complete Tool. It is not approval.

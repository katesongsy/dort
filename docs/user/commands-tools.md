# Tool commands

[User guide](README.md) · [Command reference](commands.md)

Tools has four tabs: **1 Declared**, **2 Installed**, **3 History**, **4 Settings**.

## Declared tools

`Enter` opens details. Actions:

- `c` Check installed: review detected package-manager queries, then run once.
- `i` Install missing: review one eligible set, then install serially.
- `a` Add declaration, `e` Edit declaration, `d` Remove declaration.
- `s` opens the selected tool’s provider settings from details.

Status is Installed, Missing, Version differs, Couldn't check or Needs attention. Installed means the package manager reports the package.

**Declared tools** also shows results from **Check environment** for the selected repository and profiles. Use **Check installed** to refresh them. After an install, check again before another install. Installs stop on the first failure. Earlier effects stay; there is no rollback.

## Installed packages

`2` opens the current package inventory. `F5` Check installed prepares a fresh query. `/` filters the display. `Enter` opens package details. `a` starts a declaration with the package name as the Tool ID. Edit it if needed. Saving returns to Installed.

The result needs no repository or tool declaration. With a selected repository, the catalog uses its saved Homebrew program and npm install location. PATH-only npm inventory is informational. Query approval is separate from declaration approval.

## Installation history

`3` lists install records. `Enter` opens details. `x` prepares closure of an unresolved record. `F5` refreshes the records. **Close record** runs a fresh query and acknowledges the record without retrying the install. An unresolved record does not block a later install. Records older than 90 days are removed. Retry and repair stay manual.

## Provider settings

`4` opens Settings. Select Homebrew or npm and press Enter to edit its settings, even before declaring tools.

All Homebrew tools in this repository share one local Homebrew program. All npm tools share one local Node runtime and install location. Node does not need its own declaration. Saving a provider replaces any older per-tool settings for that provider. A successful unambiguous npm check can save the detected selection; conflicting older npm choices require you to select one.

Dort derives the command search path automatically from PATH and existing local settings. Review the exact command and search path before running a package-manager check or install.

Use **Node runtime** to select a detected Node installation and its matching npm CLI. For an unusual layout, choose **Enter custom runtime** and enter both paths.

**Install location** follows the detected runtime by default. For Homebrew Node, the default is the Homebrew installation root. Pick a different folder or enter one with **Enter custom location**. That folder stays when you switch runtimes. Select **Use runtime default** to follow the runtime again. **Run npm prefix discovery** queries npm for its native location.

Dort lists packages under the install location and installs commands into its `bin` folder. You can check a read-only location. To install, choose a writable folder. Dort does not change PATH or switch your shell's Node runtime.

Saving paths stays on this host and does not run a package manager. Changing location leaves old packages in place. Revalidate settings if Node changes or disappears. If a command directory is missing from PATH, Dort shows the path to add before install.

## CLI

```sh
dort tools inspect --dry-run
dort tools inspect
dort --yes --json tools inspect

dort tools check --dry-run
dort tools check
dort tools install-missing

dort tools declare --declaration '{"id":"rg","install":{"provider":"brew","package":"ripgrep"}}'
dort tools edit --declaration '{"id":"rg","install":{"provider":"brew","package":"ripgrep"}}'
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

Check and install accept `--manifest PATH`, `--repo PATH`, repeated `--profile NAME`, and optional Homebrew paths or repository-wide npm paths:

```sh
dort tools check --program ripgrep=/opt/homebrew/bin/brew
dort tools check --npm-node /path/to/node --npm-cli /path/to/npm-cli.js --npm-prefix /path/to/global
```

Declaration JSON is one complete Tool. It is not approval.

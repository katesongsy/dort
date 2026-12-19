# Tools

Declare a tool in the manifest, find out whether the package manager reports it installed, and install what is missing. Package-manager runs are the only part of Dort that reaches outside the repository.

## Sub-features

- **Declared tools** (`1`, `t`): status Installed / Missing / Version differs / Couldn't check / Needs attention.
- **Installed packages** (`2`): current inventory, no declaration or repository needed. `a` turns a package into a declaration with the fields filled in.
- **Installation history** (`3`): install records including failures. `x` prepares closure of an unresolved record; closure re-queries and only acknowledges the unchanged record.
- **Check installed** (`c` on Declared tools, `F5` on Installed packages): reviews the detected package-manager queries, then runs them once.
- **Install missing** (`i`): review one eligible set, then install serially. First failure stops the run; earlier effects stay. A failed installer process sets the write warning; a preflight refusal does not.
- **Declaration editing**: `a` add, `e` edit, `d` remove.
- **Tool settings** (`s`, only when detection needs paths): program path, extra search directories, npm CLI and global prefix.

## How to get to it (user POV)

Press `t` for Tools. Use `1`, `2`, or `3` to switch tabs. After **Check environment**, close the environment plan and press `t`. Confirm the tool status appears without another package-manager query. From Installed, press `a` to add a declaration. The package name fills both Tool ID and Command name. After confirmation, check that the Installed list returns without another query.

CLI:

```sh
dort tools inspect --dry-run
dort --yes --json tools inspect
dort tools check --dry-run
dort tools install-missing
dort tools declare --declaration '{"id":"rg","binary":"rg","install":{"provider":"brew","package":"ripgrep"}}'
dort tools attempts
dort tools close-attempt RECORD_ID --dry-run
```

## Driving it with harness

The run starts with zero declarations, so Tools opens on "No declared tools". Add one to the manifest first:

```sh
eval "$(python3 /abs/path/to/repo/.pi/skills/verify-dort/drive.py env my-proof)"
cat >> "$DORT_REPO/dort.toml" <<'TOML'
[[tools]]
id = 'rg'
binary = 'rg'
[tools.install]
provider = 'brew'
package = 'ripgrep'
TOML
python3 .pi/skills/verify-dort/drive.py tui my-proof --label declared \
  "wait:loaded." "send:'t'" "wait:Declared tools" "snap:declared"
```

To test the package manager dropdown, open Add tool declaration and select npm:

```sh
python3 .pi/skills/verify-dort/drive.py tui my-proof --label package-manager --size 24 100 \
  "wait:loaded." "send:'t'" "wait:Declared tools" "send:'a'" \
  "wait:Choose package manager" "click:Choose package manager" "wait:Homebrew" \
  "click:npm" "send:'\r'" "wait:[npm" "snap:changed-draft" \
  "send:' '" "wait:Homebrew" "snap:keyboard-open" "send:'\x1b'" "send:'\x1b'"
```

Space opens a focused dropdown. Enter applies an open choice or reviews the form when the dropdown is closed. A choice changes the draft without saving the manifest.

Seed an npm tool and two declared runtimes, one inactive. Select the npm tool in **Declared tools** and press `e`. Open **npm runtime tool**. Confirm the saved runtime is marked **Current** and the npm tool itself is absent. Select the other runtime and press Enter. Check the draft value and confirm `dort.toml` stays unchanged.

A declaration appears without a package manager. To check list navigation, seed more rows than fit on screen. On a wide terminal, the list and details share the screen and `Tab` moves focus between them. A guarded review shows `y` only after its effects reach the bottom of the pane; `Enter` opens a review and never approves. Select a row and confirm its details appear on the right. Press End and then Up. The highlight should move up while the last row stays visible. Use Ctrl-B and Ctrl-F to page in both directions.

## Observable end state

- **Declaration added:** `dort.toml` contains the `[[tools]]` block; the Declared tab lists the tool with a status, not a blank list.
- **Check run:** status becomes Installed / Missing / Couldn't check, and `dort tools attempts` gains a record.
- **Install:** a record under `$XDG_STATE_HOME/dort/tools-attempts/`, plus the package manager's own state. Installed only means the package manager reports the package; it does not prove the command runs.

## Gotchas

- **Checking and installing reach real package managers.** This is the one feature where a disposable HOME is not enough: `brew` and `npm` write shared state. The repo's own tests use fake package managers; a real install in a verification run is out of scope. Prove the read side, and say in the proof that the install leg was not exercised.
- **Zero declarations means nothing to check.** `tools check` on an empty manifest reports nothing rather than an error.
- **Approval is separate for inventory and for declarations.** Querying installed packages does not approve a declaration write, and the reverse.
- **Checks are point-in-time.** After an install, check again before another install.
- **No rollback.** Installs stop on first failure and leave earlier effects.
- **npm needs a runtime tool.** An npm declaration with `runtime_tool` needs that tool installed too; a missing runtime is a blocked plan, not a package-manager failure.
- **`close-attempt` only acknowledges.** It re-queries and refuses if the record changed. It never retries or repairs.

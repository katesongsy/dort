# Repository create and attach

`dort init` creates a private staged Git repository at an absent path, or attaches an existing Git working tree that already has a valid `dort.toml`. It registers the repository and makes it the selected one. Clone and sync stay manual.

## Sub-features

- **Create**: absent path → staged Git repo plus a minimal manifest.
- **Attach**: existing Git tree with `dort.toml` → validate, register, select.
- **Register and select**: writes `$XDG_CONFIG_HOME/dort/local.toml`.
- **Overview** (`o`): repository path, active profiles, file counts, and history blockers.
- **Open Yazi** (`y`): browse the open repository in Yazi.
- **Profiles** (`2`) and **Environment** (`3`): local pages in Overview.
- **Forget repository** (F2 More, or `dort repo forget PATH`): switches reviewed pinned links to their live checkout, then removes the registration. A blocked switch keeps the registration and any completed switches.

## How to get to it (user POV)

A fresh terminal launch with no registered repository opens **Overview** with **Create or attach** (`n`) and **Clone repository** (`l`). In **Create or attach**, press `Tab` to edit **Path**. Review and approve **Confirm changes**, then choose **Done**. After setup, `o` shows Overview and **F2 More** still offers **Create or attach**.

With a repository open in Overview and Yazi on `PATH` when Dort starts, press `y` or choose **Open Yazi** in **F2 More**. Exit Yazi to return to Overview. Preview-only mode blocks the launch.

CLI:

```sh
dort init /path/to/new-repository
dort --yes init /path/to/existing-repository
dort repo forget /path/to/repository --dry-run
```

## Driving it with harness

`drive.py new` does this for you and records the preview and the result:

```sh
python3 .pi/skills/verify-dort/drive.py new my-proof
python3 .pi/skills/verify-dort/drive.py tui my-proof --label overview \
  "wait:loaded." "wait:Active files" "snap:overview" \
  "send:'2'" "wait:Profile definitions" "snap:profiles" \
  "send:'3'" "wait:Environment plan" "snap:environment"
```

Check the Overview footer for no Summary toggle or links to Profiles and Environment. Profiles and Environment have no Back button. Use `1`, `2`, and `3` to switch between the pages.

Run `python3 scripts/test-terminal.py --yazi` for the standalone PTY check. It uses a disposable `HOME`, an active repository outside the launch directory, and a Yazi stand-in. It checks the missing action in the footer and More, the `y` shortcut, the child working directory and terminal streams, the Overview refresh, and terminal restoration.

Check path editing and folder selection in a disposable run:

```sh
(eval "$(python3 .pi/skills/verify-dort/drive.py env my-proof)" && mkdir -p "$HOME/workspace/dortfiles")
python3 .pi/skills/verify-dort/drive.py tui my-proof --label paths \
  "wait:loaded." "send:'\x10'" "wait:Choose repository" \
  "send:'\r'" "wait:Exact repository path" "send:'\t'" \
  "send:'~/wok'" "send:'\x1b[D'" "send:'r'" "wait:~/work" \
  "send:'\x1b[C'" "send:'\t'" "wait:~/workspace/" "snap:completed" \
  "send:'\x1b[18~'" "wait:Browse paths" "snap:folders" \
  "send:'\r'" "wait:Use this folder" "send:' '" \
  "wait:~/workspace/dortfiles" "snap:selected" \
  "send:'\x1b'" "sleep:0.15" "send:'\x1b'" "sleep:0.15" "send:'\x1b'"
```

The arrow keys repair the missing letter. Tab completes the folder. F7 opens the browser. Space fills the field without submitting it.

Attaching an existing tree by hand:

```sh
eval "$(python3 /abs/path/to/repo/.pi/skills/verify-dort/drive.py env my-proof)"
mkdir -p "$HOME/existing" && git -C "$HOME/existing" init -q && printf 'schema=1\n' > "$HOME/existing/dort.toml"
dort --yes init "$HOME/existing"
```

## Observable end state

- `$XDG_CONFIG_HOME/dort/local.toml` names the repository and its id.
- `$DORT_REPO/dort.toml` exists and contains `schema=1`.
- `$DORT_REPO/.git` exists.
- A transaction directory exists under `$XDG_STATE_HOME/dort/repositories/<id>/transactions/`.
- The TUI Overview shows `Read-only data loaded.` and the repository path.

## Gotchas

- **Previews print before the write.** `dort init` without `--dry-run` prints the preview object, then does the work. Exit `2` with "write requires --yes in JSON/nonterminal mode" means it stopped after the preview.
- **Registration is global.** `local.toml` is shared by every run that uses the same `XDG_CONFIG_HOME`. Isolate it — `drive.py env` does.
- **Invalid manifest.** In Create or attach, a repairable `dort.toml` opens a draft. Cancelling leaves the manifest and registration unchanged. Saving a repair requires approval, then a separate attach review.
- **Unresolved transactions block later writes** until inspected in Recovery (`r`).
- **`--repo` picks a registered repository** for one command; it is not a path override for an unregistered tree.

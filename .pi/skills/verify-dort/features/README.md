---
# How to use this map
# Pick the feature you changed. Each file names the user path, the harness
# steps, and the observable end state that proves it. One proof per change is
# enough; check the index so you know which entry points you left uncovered.
---

# Dort feature map

A service change usually reaches the CLI and TUI. State which surface you proved.

| Feature | TUI | CLI |
| --- | --- | --- |
| [Help for the current page or form](help.md) | `F1` or `?` outside text fields | — |
| [Repository create and attach](repository.md) | `o` Overview, `F2` More → Create or attach | `dort init PATH` |
| [Profiles, clone and environment](environment.md) | `F2` More | `dort profiles`, `dort clone`, `dort environment` |
| [Files: discover, adopt, apply, keep, remove](files.md) | `f` Files | `dort files ...` |
| [Generated configuration](generated.md) | Files → Generated → New generated file | `dort files preview-generated ID` |
| [Secrets](secrets.md) | Files → Secrets | `dort secrets ...` |
| [Tools: declared, installed, history](tools.md) | `t` Tools | `dort tools ...` |
| Interactive scripts | `k` Scripts → `1` Declared → Review run | `dort scripts run ID` |
| [Manifest: checks and diagnostics](checks.md) | `z` Manifest | `dort manifest check`, `dort doctor` |
| [Git: status, diff and pinned sync](git.md) | `g` Git | `dort git status`, `dort git incoming` |
| [Recovery and history](recovery.md) | `h` History, `2` Backups, `3` Interruptions | `dort history`, `dort recovery list` |
| [Repository handoff](handoff.md) | Overview `F2 More` → Unmanage repository; blocked Apply → Review force take over and apply (`l`) | — |

## Common setup

```sh
python3 .pi/skills/verify-dort/drive.py build
python3 .pi/skills/verify-dort/drive.py new <name>
eval "$(python3 /abs/path/to/repo/.pi/skills/verify-dort/drive.py env <name>)"
```

`new` already runs `dort --yes init` against `$DORT_REPO` and drops a `demo.txt` in it. Sections use these names throughout.

Run `python3 scripts/test-interactive-scripts.py` for script approval, a terminal prompt without echo, Ctrl-C, and return to normal terminal settings. The fixture needs no `sudo`.

## Not covered here

Git staging/commit/push and general package upgrades are not implemented. A journey that needs them fails at the declaration, not at a bug — record the block in that feature's Gotchas instead of weakening the journey.

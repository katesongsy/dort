# Files

Adopt a real file from HOME into the repository, and manage the resulting link. This is Dort's core write path: a source copy, a manifest mapping and a link replacement as one recoverable transaction.

## Sub-features

- **Discover** (`2`): hidden `$HOME` entries and `$HOME/.config` entries, not repository sources. Marks entries Eligible / Group / Ignored.
- **Managed** (`1`): active files grouped by destination folder, with their link state.
- **Ignored paths** (`3`): exclusions.
- **Adopt**: copy one regular file into `files/`, add a base-profile mapping, replace the destination with a symlink.
- **Add file mapping** (`n` from Managed): save a mapping for an existing repository source, then use Apply to link it.
- **Apply** (`a` from Managed): review the selected mapping, or all marked mappings when marks exist. On Overview, `a` reviews all active links. A sensitive-looking destination name needs confirmation for that mapping ID; in scripts use `--confirm-sensitive-name ID`.
- **Unmanage** (`u`): drop the selected mapping and keep the local file; with marks present, unmanage all marked mappings.
- **Remove**: delete the managed link, keep the repository source.
- **History**: per-operation records under `$XDG_STATE_HOME/dort/repositories/<id>/transactions/`.

## How to get to it (user POV)

Press `f` to open Managed. Press `2` for Discover or `3` for Ignored paths. In Discover, `Enter` opens details. On a wide terminal, `Tab` moves focus between the list and details without changing the selected file. `i` ignores the selected path, and Space marks or unmarks it. Press `a` to adopt the selected file, or all marked files when marks exist. Review the draft. Approving **Adopt all** copies the source and creates the link immediately. No Apply follows adoption. Press `g` to open Git.

CLI:

```sh
dort --repo "$DORT_REPO" files discover
dort --repo "$DORT_REPO" files list
dort --repo "$DORT_REPO" files add --id tmux-conf --source files/.tmux.conf "$HOME/.tmux.conf"
dort --repo "$DORT_REPO" files remove tmux-conf --mode keep
```

## Driving it with drive.py (PTY harness)

Run `bash .pi/skills/verify-dort/probe-file-blockers.sh` to check that Managed and CLI Apply explain a missing repository file and a folder at the destination separately. The preview must leave both destinations unchanged.

Run `python3 scripts/test-terminal.py --manifest-reload` to edit `dort.toml` while Dort is open in a disposable HOME. The check watches Managed update without a keypress, confirms the view stays stable across unchanged polls, tests stale Apply approval, and switches repositories before editing the new manifest.

Seed `.tmux.conf` in the disposable HOME as shown in the [verification skill](../SKILL.md). Discover lists hidden HOME entries and skips Dort's own config. `discover --json` returns `{"candidates": [{"entry": {...}, "link_state", "supported_for_adoption"}]}`, so the path lives at `candidates[].entry.path`, not `candidates[].path`.

```sh
python3 .pi/skills/verify-dort/drive.py cli my-proof --label discover -- \
  --json --repo @REPO files discover
```

Check the CLI adoption and its effects:

```sh
python3 .pi/skills/verify-dort/drive.py cli my-proof --label add -- \
  --yes --repo @REPO files add --id tmux-conf --source files/.tmux.conf @HOME/.tmux.conf
[ -L "$HOME/.tmux.conf" ] && readlink "$HOME/.tmux.conf"
cat "$DORT_REPO/files/.tmux.conf"
grep -A4 tmux-conf "$DORT_REPO/dort.toml"
ls "$XDG_STATE_HOME/dort/repositories/"*/transactions/
```

TUI reach, same run:

```sh
python3 .pi/skills/verify-dort/drive.py tui my-proof --label discover \
  "wait:loaded." "send:'f'" "wait:Managed" "send:'2'" "wait:Discover" "snap:discover"
```

To compare startup and batch discovery, pass two release binaries to `.pi/skills/verify-dort/bench_tui.py` and set `--output` to an evidence directory. It alternates the binaries on the same disposable HOME and records the startup, discovery and marked-file screens for each run.

Run `python3 .pi/skills/verify-dort/bench_navigation.py BEFORE AFTER --output temp/navigation` to compare Managed cursor moves, the first Discover visit, and a return visit. Use release binaries with different filenames. The script records the rendered screens, errors, and timings. Add `--startup-only` to press `f` on the first frame. Compare the first paint, **Managed** page, file list, and completed status separately.

For a nested destination, adopt a file such as `$HOME/.config/example/theme.conf` with a mapping ID such as `theme-mapping`. In **Managed**, check that `.config`, `example`, and `theme.conf` appear in the **File** column and the leaf is **Linked**. Fold and reopen `example`. Select `theme.conf` and check the details for its mapping ID and destination.

## Review changes

Seed `.tmux.conf` in the disposable HOME. Open the ignore review and cancel:

```sh
python3 .pi/skills/verify-dort/drive.py tui my-proof --label ignore-review --size 14 48 \
  'wait:loaded.' "send:'f'" 'wait:Managed' "send:'2'" 'wait:.tmux.conf' \
  "send:'i'" 'wait:Proposed changes' 'snap:review' "send:'\x1b'" 'wait:Files / Discover' 'snap:back'
```

Repeat at `--size 24 80`. Check that both reviews show the scope and keep the action strip visible. Check that `.tmux.conf` is still Eligible after Esc.

## TUI adoption versus mapping

Follow [Manage your first file](../../../../docs/user/first-dotfile.md) with a fresh disposable HOME and separate XDG directories. For the setup step, start without a repository. Seed `.tmux.conf` and keep a backup before launching Dort. Enter the full repository path in **Create or attach**. In the **Adopt** draft, enter `~/.tmux.conf` as **TARGET**. Check that the saved mapping keeps `~/`, **Managed** shows **Linked**, and the link and repository source read the backup bytes. Check that **Unmanage** keeps those bytes in a regular file at the home path. Quit Dort, then clean up the fixture separately.

For a repository source, choose **Add file mapping** in **Files → Managed**. Use `Tab` to fill in the fields. Approve **Save manifest change**. Assert that the manifest changed and the home destination is still absent. Choose **Done**, then review and approve **Apply**. Confirm the destination is now a symlink and **Managed** shows **Linked**.

## Form pickers

Seed an inactive profile and an existing mapping with a required tool. From **Discover**, open **Adoption details** and click **Profiles (blank uses base)**. Click the inactive profile, press Esc, then reopen the picker. Confirm the profile is clear. Select it with Space and press Enter. Confirm it appears in the draft and `dort.toml` stays unchanged.

From **Managed**, select the mapping and press `e`. Open **Required tools** and confirm the saved tool is selected. Change the profiles, then open **F2 More** and press Enter on **Review changes**. Approve **Save manifest change**. Check that only the mapping profiles changed in `dort.toml` and that no link was created.

## Observable end state

An adoption worked when all four hold:

- `$HOME/<file>` is a symlink (`-L`) pointing at `$DORT_REPO/files/<source>`.
- The repository source holds the original bytes.
- `dort.toml` carries the mapping with `mode = "link"` and `profiles = ["base"]`.
- A new transaction directory exists under `$XDG_STATE_HOME/dort/repositories/<id>/transactions/`.

`files list` re-reads live state and should report `destination: Some(Symlink)`. That is the cheapest single check.

## Gotchas

- **Empty Discover.** Nothing seeded in `$HOME`, or the only entries are Dort's own config. Seed `.tmux.conf` first.
- **`--yes` required.** Nonterminal and `--json` writes exit `2` without it, printing "write requires --yes in JSON/nonterminal mode". Pass `--dry-run` to preview without the flag.
- **`--dry-run` writes nothing.** It plans the source copy, manifest edit and link replacement, and creates no backup or journal. Confirm no destination file appeared and no transaction directory was added.
- **Adoption is destructive.** The destination is replaced by a link. Backups live under the repository, not in HOME.
- **`--confirm-remove ID`** is an extra guard beyond `--yes` for `files remove --mode remove`.
- **Approval needs the whole review.** If the review opens on a summary, choose **Full effects** (`F3`). Press `End` when **End Read** is shown. Confirm only once the footer names the `y` action.
- **`Left`/`Right` (or `l`) fold and unfold a tree group** when the file list has focus. `=` expands all groups and `-` collapses all groups.
- **Preview follows links.** A selected link shows its target's content and names the followed path. Managed files preview their content too.
- **Discover names managed targets.** An already-managed target shows `Managed` with its ID and refuses adoption.
- **Groups cannot be adopted directly.** `.config` shows as Group; open it or mark its children.
- Ordinary **Apply** excludes generated files and secrets. See [Generated configuration](generated.md) and [Secrets](secrets.md) for their deployment paths.
- **Content preview reads the file.** A changed or oversized file withholds its content; the preview lists no bytes in reports.

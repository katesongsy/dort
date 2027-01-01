# Git

Inspect changes in the checkout, or check incoming commits for pinned files. Status and diff are read-only. Fetch uses a private inbox.

## Sub-features

- **Status**: staged, unstaged, and untracked paths in one list.
- **Open Lazygit** (`l`): open Lazygit in the selected repository if Dort finds it at startup. Quit Lazygit to return to Status.
- **Choose Git scope** (`w`): which repository the view covers.
- **Patch preview**: highlight a tracked change to see its patch. CLI `git diff` lists paths unless you pass `--patch`.
- **Filter** (`/`): narrow the list. Numbers are text inside a filter.

## How to get to it (user POV)

TUI: `g`. Select a change to see its patch and details on the right. In a narrow terminal, press Enter to open them. Details appear below the patch. Press Enter while reading the patch to focus the details.

CLI:

```sh
dort --repo "$DORT_REPO" git status
dort --repo "$DORT_REPO" git diff
dort --repo "$DORT_REPO" git diff --staged
dort --repo "$DORT_REPO" git diff --patch
```

## Driving it with harness

The run's repository is a real Git tree with `demo.txt` and `dort.toml` untracked, so `g` shows two entries immediately:

```sh
python3 .pi/skills/verify-dort/drive.py tui my-proof --label git \
  "wait:loaded." "send:'g'" "wait:Git / Status" "snap:status"
python3 .pi/skills/verify-dort/drive.py cli my-proof --label git-status -- \
  --repo @REPO git status
```

To prove the patch preview, commit two files in the disposable repository, then change both:

```sh
eval "$(python3 /abs/path/to/repo/.pi/skills/verify-dort/drive.py env my-proof)"
printf 'old A\n' > "$DORT_REPO/a.txt"
printf 'old B\n' > "$DORT_REPO/b.txt"
git -C "$DORT_REPO" add a.txt b.txt
git -C "$DORT_REPO" -c user.name=Smoke -c user.email=smoke@example.invalid commit -m 'Seed patches'
printf 'new A\n' > "$DORT_REPO/a.txt"
printf 'new B\n' > "$DORT_REPO/b.txt"
cd /abs/path/to/repo
python3 .pi/skills/verify-dort/drive.py tui my-proof --label git-patch --size 30 140 \
  "wait:loaded." "send:'g'" "wait:+new A" "snap:first" \
  "send:'\x1b[B'" "wait:+new B" "snap:second"
```

### Prove the Lazygit handoff

Run `python3 scripts/test-terminal.py`. With no Lazygit in an absolute PATH directory, Git Status shows no Lazygit shortcut. Pressing `l` leaves Status unchanged, shows no error, and does not run a relative PATH executable. Quitting restores the terminal. The script then puts a disposable Lazygit command on PATH and launches a new Dort session. It checks the terminal and selected repository, then verifies that Dort reflects a change when the command exits.

With Lazygit installed, open a disposable run, press `g`, then `l`. Stage a disposable file in Lazygit, then quit. Check that Dort shows the file as staged and confirm with `git diff --cached --name-only` in the disposable checkout.

### Prove pin and sync

Run `python3 .pi/skills/verify-dort/bench_pin.py BEFORE AFTER --history 10 --output temp/pin` with differently named release binaries. It times the review, approved write and refresh separately. It verifies both managed rows, the Recovery entry and the links in a disposable home.

```sh
python3 .pi/skills/verify-dort/drive.py build
bash .pi/skills/verify-dort/probe-sync.sh sync-proof
cargo test -p dort-core --test sync --locked
```

The script uses a real local Git remote and a disposable HOME with two links to one source. It drives these TUI keys:

- `f`, Down, `p`. Cancel one pin preview with `Esc`. Repeat and press `y` after the footer offers **Pin version**.
- `g`, `i`, Enter. Inspect the configured fetch source and press `y` after the footer offers **Check incoming**.
- Wait for **New version available**. Use `Esc` to leave the pin in place. Repeat the fetch, read the review with `End`, and press `y` after **Activate pinned version** appears.

The script also previews and approves a later exact commit with the CLI. It compares both links and their bytes, the checkout's index and refs, the retained prior version, and operation history. It keeps the screen and CLI evidence under `temp/verify-dort/runs/sync-proof/evidence/`. The core tests exercise stale approvals, refused inputs, and recovery after interrupted exchanges.

### Prove restore

The same script activates two updates, then runs `dort git versions` and `dort --dry-run --json git restore-version FULL_COMMIT_ID`. It checks that a write without `--yes` is refused in JSON mode.

In the TUI, press `g`, `v`, Down, then Enter to review the original commit. Press Esc to cancel. Repeat, press End to read the last effect, then press `y` when **Restore pinned version** appears. The script checks the exact link and its bytes, then runs `dort --yes --json git restore-version FULL_COMMIT_ID` with Git off `PATH`. The live link, checkout edit, refs, and index stay unchanged.

### Prove switching back to live

The same script uses **Files / Managed**, selects the pin, and presses `s` for **Switch to live**. It cancels once, approves once, then exercises `dort files unpin ID`. It checks the target link and bytes each time. It also runs Git pull outside Dort and proves that only the live link changes until the pulled commit is approved in Dort.

Run `bash .pi/skills/verify-dort/probe-blocked-pin.sh` to check **Repair pin**. The script changes the private saved copy, verifies that Dort names it without replacing it, then moves it aside. It checks that preview writes nothing and approval restores the bytes from the pinned commit without changing the Home link or checkout.

### Prove cleanup

```sh
python3 .pi/skills/verify-dort/drive.py build
bash .pi/skills/verify-dort/probe-cleanup.sh cleanup-proof
```

The script pins three commits in a disposable HOME and fetches one more without activating it. The CLI uses `dort --dry-run --json git cleanup-versions` to show which copies stay and which go. It refuses a write in JSON mode without `--yes`.

In the TUI, press `g`, then `x` for **Clean up old versions**. Press Esc to cancel, or press End to read the last effect and `y` when the footer offers approval. Check `temp/verify-dort/runs/cleanup-proof/evidence/` for the terminal captures, both stores before and after approval, and the successful restore of the kept prior version.

### Check SSH sources

Run `cargo test -p dort-core --lib git::sync::ssh::tests --locked` for supported SSH source formats. For a fetch proof, use a disposable Git server, SSH agent and `known_hosts`. Approve **Check incoming** for the SSH source. Observe the fetched commit and compare checkout refs, index and Home targets before and after. Repeat with an untrusted host key and verify the fetch stops before saving a commit.

## Observable end state

- Status lists each changed path with a kind (`untracked`, `modified`, `added`, …).
- `git diff --staged` shows only what is staged; `git diff` shows only what is not.
- The right pane shows the highlighted file’s changes. After moving down, it shows `+new B`, not `+new A`.
- Nothing in the working tree changes. `git -C "$DORT_REPO" status --porcelain` before and after must match — that is the proof the view is read-only.

## Gotchas

- **Patches show file content.** Use synthetic files in evidence. Review real patches privately.
- **Untracked files have no patch.** Add a tracked change to the fixture to test patch previews.
- **The header root is truncated** to the terminal width. Use `dort git status --json` or the repository path from `run.json` when you need the full path.
- **Scope and filter are separate.** `w` picks the repository. `/` filters the displayed paths.
- **Git and Lazygit are separate installs.** Use absolute entries on `PATH`. Dort can show Status with no Lazygit installed. Lazygit uses your Git settings.

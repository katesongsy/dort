# Repository handoff

Move installed Home links between repositories with reviewed copies and pin releases. Both flows show a preview, wait for `y` after reading, and cancel with `Esc` without changing files.

## Sub-features

- **Unmanage repository** (`Overview` → `F2 More` → `Unmanage repository`): review all verified installed links, including inactive profiles and skipped entries with reasons. Copy currently used bytes to regular Home files; pinned links copy the retained pinned version and release only replaced pins.
- **Review force take over and apply** (inside a blocked **Apply** or **Apply marked** review, key `l`): open a preview without writing files. The preview lists blocked links from another repository plus any remaining file changes. Approval runs the takeover, then applies the remaining files. Files does not offer takeover outside Apply.
- **Separate approval**: the review is preview only. Read to the end and wait for the `y` action, or press `Esc` to cancel.

## How to get to it (user POV)

1. Register an older repository and a replacement repository whose manifests list the same Home paths.
2. Open the replacement repository, mark mappings to move if needed, then choose **Apply** or **Apply marked**. In the blocked review, choose **Review force take over and apply** (`l`). Nothing changes until `y` approves.
3. For **Unmanage repository**, choose the old repository in `Overview` (or `Ctrl-P` for this session), open `F2 More`, and choose **Unmanage repository**.
4. Read the review. `Esc` cancels. Press `End` if offered, wait for the `y` action, then approve.

## Driving it with drive.py

Build once and create a disposable run. Run the fixture in its isolated environment:

```sh
python3 .pi/skills/verify-dort/drive.py build
DORT=/abs/path/to/repo/target/debug/dort
python3 .pi/skills/verify-dort/drive.py new handoff-proof
eval "$(python3 /abs/path/to/repo/.pi/skills/verify-dort/drive.py env handoff-proof)"
OLD="$DORT_REPO"
NEW=$(python3 -c 'import os; print(os.path.realpath(os.environ["HOME"]+"/../replacement"))')
```

Keep `DORT` absolute: `drive.py env` changes into `$HOME`, and a system `dort` may be an older build without handoff support.

Seed the old repository with `live`, `pin`, `keep` and `inactive` mappings (`inactive` uses profile `dev`), commit it, set `dev` on for the first apply, apply, pin `pin` and `keep`, then set `dev` off and change the old checkout bytes for `pin` and `keep`:

```sh
cat > "$OLD/dort.toml" <<'EOF'
schema=1
[profiles]
available=['dev']

[[files]]
id='live'
source='live'
target='~/.live'
mode='link'

[[files]]
id='pin'
source='pin'
target='~/.pin'
mode='link'

[[files]]
id='keep'
source='keep'
target='~/.keep'
mode='link'

[[files]]
id='inactive'
source='inactive'
target='~/.inactive'
mode='link'
profiles=['dev']
EOF
for id in live pin keep inactive; do printf 'original %s\n' "$id" > "$OLD/$id"; done
rm -f "$OLD/demo.txt"
git -C "$OLD" add --all
git -C "$OLD" -c user.name=Fixture -c user.email=fixture@example.invalid -c commit.gpgSign=false commit -m fixture -q
"$DORT" --yes --repo "$OLD" profiles set dev on
"$DORT" --yes --repo "$OLD" files apply
"$DORT" --yes --repo "$OLD" files pin pin
"$DORT" --yes --repo "$OLD" files pin keep
"$DORT" --yes --repo "$OLD" profiles set dev off
printf 'newer checkout pin\n' > "$OLD/pin"
printf 'newer checkout keep\n' > "$OLD/keep"
```

Create and select the replacement repository with `incoming` sources:

```sh
mkdir -p "$NEW" && git -C "$NEW" init -q
cat > "$NEW/dort.toml" <<'EOF'
schema=1

[[files]]
id='live'
source='live'
target='~/.live'
mode='link'

[[files]]
id='pin'
source='pin'
target='~/.pin'
mode='link'

[[files]]
id='keep'
source='keep'
target='~/.keep'
mode='link'

[[files]]
id='inactive'
source='inactive'
target='~/.inactive'
mode='link'
EOF
for id in live pin keep inactive; do printf 'incoming %s\n' "$id" > "$NEW/$id"; done
git -C "$NEW" add --all
git -C "$NEW" -c user.name=Fixture -c user.email=fixture@example.invalid -c commit.gpgSign=false commit -m fixture -q
"$DORT" --yes init "$NEW"
```

### Take over selected links and leave another pin unchanged

In `Files / Managed`, initial selection is `live` in manifest order. Mark `live` and `pin` (`Space`, `Down`, `Space`), leaving `keep` unmarked. Review, cancel, review through a blocked Apply, then approve:

```sh
python3 .pi/skills/verify-dort/drive.py tui handoff-proof --label takeover \
  --size 34 110 \
  "wait:loaded." "send:'f'" "wait:Managed" \
  "send:' '" "send:'\x1b[B'" "send:' '" \
  "send:'a'" "wait:Review force take over and apply" "snap:blocked-apply" \
  "send:'l'" "wait:Nothing has changed yet" "snap:takeover-review" \
  "send:'\x1b'" "wait:Managed" "snap:cancelled" \
  "send:'a'" "wait:Review force take over and apply" \
  "send:'l'" "wait:Nothing has changed yet" \
  "send:'\x1b[F'" "wait:y Force take over and apply" "snap:ready" \
  "send:'y'" "wait:Finished" "snap:result"
```

Observe directly after `takeover`:

```sh
[ -L "$HOME/.live" ] && readlink "$HOME/.live"   # -> $NEW/live
[ -L "$HOME/.pin" ] && readlink "$HOME/.pin"     # -> $NEW/pin
[ -L "$HOME/.keep" ] && readlink "$HOME/.keep"   # still the old retained pin
"$DORT" --repo "$OLD" files pins                  # keep remains pinned at the same commit
```

### Unmanage the old repository and copy pinned bytes

Select the old repository for the next invocation. From a shell:

```sh
"$DORT" --yes init "$OLD"
```

Cancel a review first, then observe no state change:

```sh
python3 .pi/skills/verify-dort/drive.py tui handoff-proof --label unmanage-cancel \
  --size 34 110 \
  "wait:loaded." "wait:Repo: repo" \
  "send:'\x1bOQ'" "wait:More actions" "send:'\x1b[F'" "send:'\r'" \
  "wait:Verified links:" "snap:review" \
  "send:'\x1b'" "wait:Repository details" "snap:cancelled"
```

Compare links, pins and handoff transactions before and after; they must match. Then approve:

```sh
python3 .pi/skills/verify-dort/drive.py tui handoff-proof --label unmanage-approve \
  --size 34 110 \
  "wait:loaded." "wait:Repo: repo" \
  "send:'\x1bOQ'" "wait:More actions" "send:'\x1b[F'" "send:'\r'" \
  "wait:Verified links:" "snap:review" \
  "send:'\x1b[F'" "wait:y Unmanage repository" \
  "snap:ready" "send:'y'" "wait:Finished" "snap:result"
```

Observe directly after `unmanage`:

```sh
[ ! -L "$HOME/.keep" ] && cat "$HOME/.keep"       # original keep, not newer checkout bytes
[ ! -L "$HOME/.inactive" ] && cat "$HOME/.inactive"
cat "$OLD/pin" && cat "$OLD/keep"                 # old checkout still has newer bytes
"$DORT" --repo "$OLD" files pins                  # no pinned files
find "$XDG_STATE_HOME/dort/repositories" -name handoff-intent.json
```

## Observable end state

- Takeover: selected `live` and `pin` links point to the replacement repository; unselected `keep` link still points to the old retained pin and remains in the old pin record. A cancelled review changes no link, pin or transaction.
- Unmanage: verified installed links become regular Home files; a pinned link copies its retained pinned bytes, never newer checkout bytes. Skipped entries and blockers appear in the review. Released pins leave the old pin record valid, with an empty `pins` map when none remain. Manifest, registration and history stay in place.
- Each approved flow creates a completed handoff transaction under the old repository state and can be undone from Recovery.

## Gotchas

- Preview text wraps paths at narrow widths. Use `--size 34 110` so both links and comparison lines are readable.
- A guarded review needs `End` until the footer names the `y` action. On short reviews the approval may appear immediately; `y` is still a separate step after review.
- Wait for `Verified links:` before sending `End`; `Unmanage repository` also appears in the More menu before the review opens.
- `pin` and `keep` in the fixture use the same commit; keep them separate from any real home state. Use only disposable `drive.py` runs.
- After takeover, `Ctrl-P` works too, but known roots sort by repository hash. Re-select the old repository with `"$DORT" --yes init "$OLD"` for a deterministic session.
- This surface is TUI-only. The core `handoff` module has no shared CLI subcommand yet.

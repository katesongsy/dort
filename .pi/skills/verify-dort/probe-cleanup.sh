#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd -P)
name=${1:-cleanup-proof}
driver="$root/.pi/skills/verify-dort/drive.py"
bin="$root/target/debug/dort"
python3 "$driver" new "$name"
trap 'python3 "$driver" cleanup "$name"' EXIT
eval "$(python3 "$driver" env "$name")"
cat > "$DORT_REPO/dort.toml" <<'MANIFEST'
schema = 1
[[files]]
id = "pin"
source = "settings"
target = "~/.pin"
mode = "link"
MANIFEST
commit() {
  printf '%s\n' "$2" > "$1/settings"
  git -C "$1" add .
  git -C "$1" -c user.name=Dort -c user.email=dort@example.invalid -c commit.gpgsign=false commit -qm "$2"
  git -C "$1" rev-parse HEAD
}
first=$(commit "$DORT_REPO" 'first settings')
upstream="$HOME/../upstream"
git clone -q --no-local "$DORT_REPO" "$upstream"
upstream=$(cd "$upstream" && pwd -P)
git -C "$DORT_REPO" remote add origin "$upstream"
"$bin" --yes files apply
python3 "$driver" tui "$name" --label pin --size 30 120 \
  "wait:loaded." "send:'f'" "wait:Managed" "send:'p'" "wait:y Pin version" \
  "send:'y'" "wait:Enter Done"
state_repo=$(dirname "$(dirname "$(dirname "$(dirname "$(readlink "$HOME/.pin")")")")")
second=$(commit "$upstream" 'second settings')
"$bin" --yes --json git incoming > "$DORT_EVIDENCE/fetch-second.json"
"$bin" --yes --json git activate "$second" > "$DORT_EVIDENCE/activate-second.json"
third=$(commit "$upstream" 'third settings')
"$bin" --yes --json git incoming > "$DORT_EVIDENCE/fetch-third.json"
"$bin" --yes --json git activate "$third" > "$DORT_EVIDENCE/activate-third.json"
unused=$(commit "$upstream" 'fetch only')
"$bin" --yes --json git incoming > "$DORT_EVIDENCE/fetch-unused.json"
record_state() {
  {
    git -C "$DORT_REPO" rev-parse HEAD
    git -C "$DORT_REPO" show-ref
    shasum "$DORT_REPO/.git/index" "$DORT_REPO/dort.toml" "$state_repo/pins/active.json"
    ls -1 "$state_repo/transactions"
    readlink "$HOME/.pin"
    cat "$HOME/.pin"
  } > "$DORT_EVIDENCE/$1.txt"
}
record_stores() {
  find "$state_repo/pins/versions" "$state_repo/inbox" -maxdepth 1 -type d | sort > "$DORT_EVIDENCE/$1.txt"
}
record_state before
record_stores copies-before
python3 "$driver" cli "$name" --label cleanup-dry-run -- --dry-run --json git cleanup-versions
refused=0
python3 "$driver" cli "$name" --label cleanup-no-approval -- --json git cleanup-versions || refused=$?
[ "$refused" = 2 ]
python3 "$driver" tui "$name" --label cleanup-cancel --size 19 96 \
  "wait:loaded." "send:'g'" "wait:x Clean up old versions" "send:'x'" \
  "wait:Keep active version: $third" "send:'y'" "sleep:0.15" \
  "wait:Keep active version: $third" "snap:early-y" "send:'\x1b'" "wait:Git / Status"
record_state cancelled
record_stores copies-cancelled
cmp "$DORT_EVIDENCE/before.txt" "$DORT_EVIDENCE/cancelled.txt"
cmp "$DORT_EVIDENCE/copies-before.txt" "$DORT_EVIDENCE/copies-cancelled.txt"
python3 "$driver" tui "$name" --label cleanup-approve --size 19 96 \
  "wait:loaded." "send:'g'" "wait:x Clean up old versions" "send:'x'" \
  "wait:Keep active version: $third" "send:'\x1b[F'" "wait:y Clean up old versions" \
  "snap:cleanup-review-end" "send:'y'" "wait:Cleanup complete" "snap:removed"
[ ! -e "$state_repo/pins/versions/$first" ]
[ ! -e "$state_repo/inbox/$unused" ]
for commit in "$second" "$third"; do
  [ -d "$state_repo/pins/versions/$commit" ]
  [ -d "$state_repo/inbox/$commit" ]
done
record_state cleaned
record_stores copies-cleaned
cmp "$DORT_EVIDENCE/before.txt" "$DORT_EVIDENCE/cleaned.txt"
python3 "$driver" cli "$name" --label cleanup-no-op -- --json git cleanup-versions
python3 "$driver" tui "$name" --label cleanup-no-op --size 25 100 \
  "wait:loaded." "send:'g'" "wait:x Clean up old versions" "send:'x'" \
  "send:'\x1b[F'" "wait:No unused copies to remove." "send:'y'" "snap:unchanged" "send:'\x1b'"
"$bin" --yes --json git incoming > "$DORT_EVIDENCE/refetch-unused.json"
[ -d "$state_repo/inbox/$unused" ]
python3 "$driver" cli "$name" --label cleanup-approve -- --yes --json git cleanup-versions
[ ! -e "$state_repo/inbox/$unused" ]
record_state cleaned-cli
cmp "$DORT_EVIDENCE/before.txt" "$DORT_EVIDENCE/cleaned-cli.txt"
if "$bin" --dry-run git restore-version "$first" > "$DORT_EVIDENCE/restore-old.txt" 2>&1; then
  echo 'Cleaned version was still restorable.' >&2
  exit 1
fi
python3 "$driver" tui "$name" --label restore-after-cleanup --size 30 122 \
  "wait:loaded." "send:'g'" "wait:v Versions" "send:'v'" "wait:Previous versions" \
  "send:'\x1b[F'" "wait:This version's saved files are missing." "wait:Choose a version" \
  "send:'\r'" "wait:Previous versions" "snap:unavailable" \
  "send:'\x1b[H\r'" "wait:Exact commit: $second" "snap:available" "send:'\x1b'"
grep -F 'Choose another version.' "$DORT_EVIDENCE/restore-old.txt"
record_state restore-reviewed
cmp "$DORT_EVIDENCE/cleaned-cli.txt" "$DORT_EVIDENCE/restore-reviewed.txt"
"$bin" --yes --json git restore-version "$second" > "$DORT_EVIDENCE/restore-prior.json"
[ "$(cat "$HOME/.pin")" = 'second settings' ]
record_state restored
trap - EXIT
python3 "$driver" cleanup "$name"
python3 "$driver" doctor

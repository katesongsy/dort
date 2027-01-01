#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd -P)
name=${1:-blocked-pin}
driver="$root/.pi/skills/verify-dort/drive.py"
bin="$root/target/debug/dort"
python3 "$driver" new "$name"
trap 'python3 "$driver" cleanup "$name"' EXIT
eval "$(python3 "$driver" env "$name")"
cat > "$DORT_REPO/dort.toml" <<'MANIFEST'
schema = 1
[[files]]
id = "fish-config"
source = "config.fish"
target = "~/.config/fish/config.fish"
mode = "link"
MANIFEST
printf 'pinned settings\n' > "$DORT_REPO/config.fish"
git -C "$DORT_REPO" add .
git -C "$DORT_REPO" -c user.name=Dort -c user.email=dort@example.invalid -c commit.gpgsign=false commit -m initial
"$bin" --yes files apply
"$bin" --yes files pin fish-config
home_file="$HOME/.config/fish/config.fish"
retained=$(readlink "$home_file")
cp "$retained" "$DORT_EVIDENCE/expected.txt"
printf 'live settings\n' > "$DORT_REPO/config.fish"
chmod u+w "$retained"
permissions_status=0
"$bin" --dry-run files repair-pin fish-config > "$DORT_EVIDENCE/repair-permissions.txt" 2>&1 || permissions_status=$?
[ "$permissions_status" -eq 2 ]
grep -F "The saved copy's permissions no longer match" "$DORT_EVIDENCE/repair-permissions.txt"
printf 'local changes\n' > "$retained"
chmod u-w "$retained"
set +e
"$bin" status > "$DORT_EVIDENCE/blocked.txt" 2>&1
status=$?
"$bin" --dry-run files repair-pin fish-config > "$DORT_EVIDENCE/repair-changed.txt" 2>&1
repair=$?
set -e
[ "$status" -eq 4 ]
[ "$repair" -ne 0 ]
grep -F 'fish-config: Blocked' "$DORT_EVIDENCE/blocked.txt"
cat "$DORT_EVIDENCE/repair-changed.txt"
[ "$(<"$retained")" = 'local changes' ]
python3 "$driver" tui "$name" --label blocked-pin --size 33 145 \
  "wait:loaded." "send:'f'" "wait:Managed" "send:'='" "wait:config.fish" \
  "send:'\x1b[B\x1b[B'" "wait:Status: Blocked" "wait:p Repair pin" \
  "wait:Reason: The saved copy has different contents" "snap:blocked" "send:'p'" \
  "wait:Could not finish" "wait:The saved copy has different contents" \
  "wait:Move the saved copy" "snap:repair-blocked"
grep -Fx 'error: The saved copy has different contents from the pinned Git version.' "$DORT_EVIDENCE/repair-changed.txt"
grep -F 'Move the saved copy' "$DORT_EVIDENCE/repair-changed.txt"
mv "$retained" "$DORT_EVIDENCE/local-changes.txt"
missing_status=0
"$bin" status > "$DORT_EVIDENCE/missing.txt" 2>&1 || missing_status=$?
[ "$missing_status" -eq 4 ]
grep -F 'The saved copy for this pin is missing.' "$DORT_EVIDENCE/missing.txt"
"$bin" --dry-run files repair-pin fish-config > "$DORT_EVIDENCE/repair-preview.txt" 2>&1
[ ! -e "$retained" ]
python3 "$driver" tui "$name" --label repair-pin --size 33 145 \
  "wait:loaded." "send:'f'" "wait:Managed" "send:'='" "wait:config.fish" \
  "send:'\x1b[B\x1b[B'" "wait:Status: Blocked" "send:'p'" "wait:y Repair pin" "snap:repair-plan" \
  "send:'y'" "wait:Enter Done" "snap:repaired"
[ "$(readlink "$home_file")" = "$retained" ]
cmp "$home_file" "$DORT_EVIDENCE/expected.txt"
[ "$(<"$DORT_EVIDENCE/local-changes.txt")" = 'local changes' ]
[ "$(<"$DORT_REPO/config.fish")" = 'live settings' ]
"$bin" files pins > "$DORT_EVIDENCE/final-pins.txt"
! grep -F 'Needs attention' "$DORT_EVIDENCE/final-pins.txt"

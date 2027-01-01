#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd -P)
name=${1:-file-blockers}
driver="$root/.pi/skills/verify-dort/drive.py"
bin="$root/target/debug/dort"
python3 "$driver" new "$name"
trap 'python3 "$driver" cleanup "$name"' EXIT
eval "$(python3 "$driver" env "$name")"
cat > "$DORT_REPO/dort.toml" <<'MANIFEST'
schema = 1
[[files]]
id = "missing"
source = "missing-settings"
target = "~/.a-missing"
mode = "link"
[[files]]
id = "folder"
source = "folder-settings"
target = "~/.b-folder"
mode = "link"
MANIFEST
printf 'ordinary settings\n' > "$DORT_REPO/folder-settings"
mkdir "$HOME/.b-folder"
status=0
"$bin" --dry-run files apply > "$DORT_EVIDENCE/apply.txt" 2>&1 || status=$?
[ "$status" -eq 4 ]
python3 "$driver" tui "$name" --label reasons --size 31 140 \
  "wait:loaded." "send:'f'" "wait:Managed" \
  "wait:The repository file is missing." "snap:missing" \
  "send:'\x1b[B'" "wait:A folder already exists at the destination." "snap:folder"
grep -F 'The repository file is missing. Restore it or choose another file.' "$DORT_EVIDENCE/apply.txt"
grep -F 'A folder already exists at the destination. Choose another destination for the link.' "$DORT_EVIDENCE/apply.txt"
[ ! -e "$HOME/.a-missing" ]
[ ! -L "$HOME/.a-missing" ]
[ -d "$HOME/.b-folder" ]
[ ! -L "$HOME/.b-folder" ]

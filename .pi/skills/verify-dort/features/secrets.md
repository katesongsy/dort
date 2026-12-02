# Secrets

## Sub-features

- Host X25519 key, repeat-safe public recipient setup, and adding another recipient.
- Edit a secret locally and review the encrypted save. Review deployment of a private copy.
- Encrypted backups on replacement. Declared destinations stay out of file discovery, previews and adoption.

## How to get to it (user POV)

Open **Files → Secrets** with the intended repository selected, or use `dort secrets`. Add a `[[secrets]]` declaration to `dort.toml` first. See [user guide](../../../../docs/user/secrets.md).

## Driving it with verify-dort

Create a disposable run named `secrets` with `drive.py new`. From the checkout, save `ROOT=$PWD`, then load `drive.py env secrets` and seed the repository and test editor:

```sh
cat >> "$DORT_REPO/dort.toml" <<'EOF'

[[secrets]]
id = "fixture"
target = "~/.ordinary"
EOF
cat > "$HOME/fixture-editor" <<'EOF'
#!/bin/sh
printf 'synthetic-secret-marker' > "$1"
EOF
chmod 700 "$HOME/fixture-editor"
cd "$ROOT"
```

CLI setup: `dort --yes secrets init`, then `dort --yes secrets recipients add`. Set `VISUAL="$HOME/fixture-editor"` when running `dort --yes secrets edit fixture` directly in the disposable shell. Run `dort --json secrets deploy fixture` and assert `.ordinary` is still absent. Repeat with `--yes` to publish.

For TUI setup, start a fresh run and use these steps:

```sh
python3 .pi/skills/verify-dort/drive.py tui --visual "$HOME/fixture-editor" secrets \
  'wait:loaded.' "send:'f'" 'wait:6 Secrets' 'click:6 Secrets' 'wait:Files / Secrets' \
  "send:'\x1bOP'" 'wait:Declare a secret' "send:'\x1b'" \
  'wait:Set up key' "send:'k'" 'wait:Review changes' \
  "send:'\x1bOP'" 'wait:Review secret changes' "send:'\x1b'" "send:'y'" \
  'wait:This host' 'wait:Add this key' "send:'a'" 'wait:Review changes' "send:'y'" \
  'wait:Deploy' "send:'e'" 'wait:Contents hidden.' 'snap:edit-review' "send:'y'" \
  'wait:Created:' "send:'\x1b'" 'wait:Deploy' "send:'d'" 'wait:Contents hidden.' \
  'snap:deploy-review' "send:'y'" 'wait:Created:' 'snap:receipt'
```

Inspect `secrets/recipients.txt` for the public recipient and `secrets/fixture.age` for the age file header. Assert the local file has the exact fixture bytes and mode `0600`. Search the captures, ciphertext and CLI output for the marker; it must only appear in the local file. For replacement, change the editor's synthetic contents, repeat edit and deploy and inspect the encrypted backup and `0600` permissions. Confirm `dort files discover` does not report `.ordinary`.

## Gotchas

- The PTY harness strips ambient `VISUAL` and takes `--visual` explicitly. The synthetic editor must be silent so it does not put any fixture bytes on the terminal.
- Reset the disposable run between setup proofs. Reopening an existing run continues with its real key and ciphertext.
- Keep key material out of evidence. Compare the public value and check private key mode without printing the key.

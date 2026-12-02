# Secrets

## Sub-features

- Register a secret ID and Home path with a manifest review.
- Host X25519 key, repeat-safe public recipient setup, and adding another recipient.
- Edit a secret locally and review the encrypted save. Review deployment of a private copy.
- Encrypted backups on replacement. Declared destinations stay out of file discovery, previews and adoption.

## How to get to it (user POV)

Open **Files → Secrets** with the intended repository selected, then choose **Add secret**. In the CLI use `dort secrets add ID TARGET`. See the [Secrets guide](../../../../docs/user/secrets.md).

## Driving it with verify-dort

Create a disposable run named `secrets` with `drive.py new`. From the checkout, save `ROOT=$PWD`, then load `drive.py env secrets` and create the test editor:

```sh
cat > "$HOME/fixture-editor" <<'EOF'
#!/bin/sh
printf 'synthetic-secret-marker' > "$1"
EOF
chmod 700 "$HOME/fixture-editor"
cd "$ROOT"
```

CLI setup: run `dort --json --dry-run secrets add fixture '~/.ordinary'` and confirm the manifest is unchanged. Repeat with `--yes` instead of `--dry-run`. Confirm `dort secrets list` shows `fixture` with `~/.ordinary` and no local file, `.age` file, or key exists. Run `dort --yes secrets init`, then `dort --yes secrets recipients add`. Set `VISUAL="$HOME/fixture-editor"` when running `dort --yes secrets edit fixture` directly in the disposable shell. Run `dort --json secrets deploy fixture` and assert `.ordinary` is still absent. Repeat with `--yes` to publish.

For TUI setup, start a fresh run and create the test editor again. Register the secret first:

```sh
python3 .pi/skills/verify-dort/drive.py tui secrets \
  'wait:loaded.' "send:'f'" 'wait:6 Secrets' 'click:6 Secrets' 'wait:Files / Secrets' \
  "send:'n'" 'wait:Secret name' "send:'fixture\t~/.ordinary\r'" \
  'wait:Save name and path' 'snap:add-review' "send:'y'" \
  'wait:Choose Set up key' 'snap:registered'
```

Confirm the manifest has the new entry and contains its previous declarations. Check that the local file, `.age` file, and key are absent. Then set up the host and exercise edit and deploy:

```sh
python3 .pi/skills/verify-dort/drive.py tui --visual "$HOME/fixture-editor" secrets \
  'wait:loaded.' "send:'f'" 'wait:6 Secrets' 'click:6 Secrets' 'wait:Files / Secrets' \
  "send:'\x1bOP'" 'wait:Add a secret' "send:'\x1b'" \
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

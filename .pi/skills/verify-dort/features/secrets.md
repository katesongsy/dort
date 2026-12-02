# Secrets

## How to get to it

Open **Files → Secrets** with the intended repository selected. Choose **Add secret** to register a name and local path. See the [Secrets guide](../../../../docs/user/secrets.md).

## CLI import

Run `drive.py build` and create a disposable run with `drive.py new secrets-cli`. Save `ROOT=$PWD` and load `drive.py env secrets-cli`. Use the built binary and seed a neutral-looking file outside the repository:

```sh
dort() { "$ROOT/target/debug/dort" --repo "$DORT_REPO" "$@"; }
printf 'synthetic-secret-marker' > "$HOME/.ordinary"
chmod 0644 "$HOME/.ordinary"
dort --yes secrets add fixture '~/.ordinary'
dort --yes secrets init
dort --yes secrets recipients add
dort --json --dry-run --yes secrets import fixture
test ! -e "$DORT_REPO/secrets/fixture.age"
dort --yes secrets import fixture
```

Confirm the review names both files without the fixture bytes. The receipt says the encrypted copy was saved and the local file was unchanged. Compare the local bytes and mode before and after. Check that `secrets/fixture.age` starts with `age-encryption.org/v1` and does not contain the marker. Before import, `dort secrets edit fixture` must point to import without opening the editor, even with `VISUAL` and `EDITOR` unset.

## TUI onboarding and import

Create a fresh run with `drive.py new secrets`. Save `ROOT=$PWD`, load `drive.py env secrets`, and seed the same local file. Create a silent editor that leaves a marker if called:

```sh
printf 'synthetic-secret-marker' > "$HOME/.ordinary"
chmod 0644 "$HOME/.ordinary"
cat > "$HOME/fixture-editor" <<'EOF'
#!/bin/sh
: > "$HOME/editor-opened"
EOF
chmod 700 "$HOME/fixture-editor"
cd "$ROOT"
```

Register the file, set up keys, and import:

```sh
python3 .pi/skills/verify-dort/drive.py tui --visual "$HOME/fixture-editor" secrets \
  'wait:loaded.' "send:'f'" 'wait:6 Secrets' 'click:6 Secrets' 'wait:Files / Secrets' \
  "send:'n'" 'wait:Secret name' "send:'fixture\t~/.ordinary\r'" \
  'wait:Save name and path' "send:'y'" 'wait:Local file found' \
  "send:'\x1b'" 'snap:main-no-back' "send:'k'" 'wait:Your private key unlocks files' \
  "send:'y'" "wait:This computer's public key" 'snap:keys' \
  "send:'a'" 'wait:Let this computer unlock new saves' "send:'y'" \
  'wait:Enter Import existing file' "send:'\r'" 'wait:Local file (unchanged)' \
  'snap:import-review' 'wait:Save encrypted secret' "send:'y'" \
  'wait:Encrypted copy saved. Local file unchanged.' 'snap:import-receipt' \
  "send:'\x1b'" 'wait:Enter Review deploy' 'snap:saved-actions' \
  "send:'\r'" 'wait:Deploy secret' 'snap:deploy-review' "send:'\x1b'"
```

Check the main footer has no Back and Escape leaves you in Secrets. Keys shows the computer's public key, both key file paths, and Back. Check that the import review has Back and names both files. Confirm `editor-opened` is absent, the local file still has the original bytes and mode `0644`, and the `.age` file contains no fixture bytes. Search the captured screens and the repository files for the marker, including the manifest and untracked `.age` file. `dort files discover` should omit `.ordinary`.

## Create, edit, and deploy

Register another secret with a missing local file. Select it in the TUI and check for **Enter Create new secret**. Use the no-op fixture editor above. It should leave `editor-opened`, show the no-content guidance, and create no `.age` file. Then change the fixture editor to write silent synthetic content to `"$1"`. Confirm Create saves only the encrypted copy, and **Edit encrypted copy** opens the editor for a saved secret. Review a changed save and check its encrypted backup. To verify deploy, select the imported file and approve **Review deploy** separately. Check the local file is now `0600` and the encrypted backup exists.

## Gotchas

- The TUI driver strips ambient `VISUAL`. Set `--visual` explicitly and use a silent fixture editor.
- Reset the disposable run between first-use proofs. Reopening reuses its keys and ciphertext.
- Keep private key bytes out of evidence. Check the path and permissions instead.

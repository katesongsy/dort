# Generated configuration

Preview how a repository template will render for this computer.

## Sub-features

- Create and edit inline templates from Files → Generated (`4`).
- Substitute named values from `dort.toml`.
- Check whether the destination exists without opening it.
- Preview without creating or changing files.

## How to get to it (user POV)

In **Files → Generated (`4`)**, choose **New generated file** (`s`). Enter an ID, destination, and template. Enter adds a line in Template. Use **Open in editor** (`F5`) to edit outside Dort. Press Esc to leave the field, then Enter to continue. Fill in the named inputs, then review and save. Select a saved template and choose **Preview generated file** (`v`). For an inline template, choose **Edit generated file** (`e`).

## Driving it with drive.py

Run these commands from the checkout. They use a disposable HOME.

```sh
set -e
drive="$PWD/.pi/skills/verify-dort/drive.py"
python3 "$drive" build
python3 "$drive" new generated-preview
(
  eval "$(python3 "$drive" env generated-preview)"
  mkdir -p "$DORT_REPO/templates"
  printf 'font-size = {{ size }}\n' > "$DORT_REPO/templates/editor.conf"
  cat >> "$DORT_REPO/dort.toml" <<'TOML'

[[files]]
id = "editor"
source = "templates/editor.conf"
target = "~/.editor.conf"
mode = "template"
inputs = { size = "18" }
TOML
)
python3 "$drive" tui generated-preview --label preview \
  "wait:loaded." "send:'f'" "wait:Managed" "send:'4'" "wait:Preview generated file" \
  "click:Preview generated file" "wait:font-size = 18" \
  "wait:Status: New file" "snap:output"
python3 "$drive" cli generated-preview --label cli-preview -- \
  --json --repo @REPO files preview-generated editor
(
  eval "$(python3 "$drive" env generated-preview)"
  test ! -e "$HOME/.editor.conf" && test ! -L "$HOME/.editor.conf"
  printf 'font-size = 27\n' > "$HOME/.editor.conf"
)
python3 "$drive" tui generated-preview --label existing \
  "wait:loaded." "send:'f'" "wait:Managed" "send:'4'" "wait:Preview generated file" \
  "send:'v'" "wait:font-size = 18" \
  "wait:Unrecorded existing file" "snap:existing" \
  "send:'\x1b'" "wait:Files / Generated"
(
  eval "$(python3 "$drive" env generated-preview)"
  printf 'font-size = 27\n' | cmp - "$HOME/.editor.conf"
  printf 'font-size = {{ missing }}\n' > "$DORT_REPO/templates/editor.conf"
)
python3 "$drive" tui generated-preview --label missing-input \
  "wait:loaded." "send:'f'" "wait:Managed" "send:'4'" "wait:Preview generated file" \
  "send:'\r'" "wait:Missing input missing" "snap:missing-input"
python3 "$drive" cleanup generated-preview
```

The CLI output should contain the same rendered line. The PTY driver checks that Dort restores the terminal when it exits. If a step fails, run `python3 "$drive" cleanup generated-preview` separately to remove the disposable home and keep the evidence.

## Create and edit a template

Start with a blank repository and an existing local destination. Run from the checkout.

```sh
set -e
drive="$PWD/.pi/skills/verify-dort/drive.py"
python3 "$drive" build
python3 "$drive" new generated-setup-proof
(
  eval "$(python3 "$drive" env generated-setup-proof)"
  cp "$DORT_REPO/dort.toml" "$DORT_EVIDENCE/before.toml"
  printf 'local settings\n' > "$HOME/.editor.conf"
  cp "$HOME/.editor.conf" "$DORT_EVIDENCE/home-before.txt"
)
python3 "$drive" tui generated-setup-proof --label cancel \
  'wait:loaded.' "send:'f'" "wait:Managed" "send:'4'" 'wait:New generated file' "send:'s'" \
  'wait:Open in editor' "send:'editor\t~/.editor.conf\tfont-size = {{ size }}'" \
  'wait:font-size' "send:'\x1b'" 'wait:Enter Continue' "send:'\r'" \
  'wait:Input: size' "send:'18'" "send:'\x1b'" 'wait:Enter Review' "send:'\r'" \
  'wait:font-size = 18' 'snap:review' "send:'\x1b'" 'wait:Input: size' \
  'click:1 Managed' 'wait:Destination: Files / Managed' 'snap:discard' \
  "send:'\x1b'" 'wait:Input: size' 'click:1 Managed' 'wait:Destination: Files / Managed' \
  "send:'d'" 'wait:No mappings' 'wait:Files / Managed'
(
  eval "$(python3 "$drive" env generated-setup-proof)"
  cmp "$DORT_EVIDENCE/before.toml" "$DORT_REPO/dort.toml"
  cmp "$DORT_EVIDENCE/home-before.txt" "$HOME/.editor.conf"
)
python3 "$drive" tui generated-setup-proof --label save \
  'wait:loaded.' "send:'f'" "wait:Managed" "send:'4'" 'wait:New generated file' "send:'s'" \
  'wait:Open in editor' "send:'editor\t~/.editor.conf\tfont-size = {{ size }}\r'" \
  'wait:font-size' "send:'\x1b[200~color = dark\n\x1b[201~'" 'wait:color = dark' \
  "send:'\x1b'" 'wait:Enter Continue' "send:'\r'" 'wait:Input: size' \
  "send:'18'" "send:'\x1b'" 'wait:Enter Review' "send:'\r'" 'wait:font-size = 18' \
  'wait:color = dark' 'wait:y Save generated file' 'snap:review' "send:'y'" \
  'wait:Manifest change completed.' 'snap:saved' 'click:Enter Done' 'wait:Files / Generated'
python3 "$drive" tui generated-setup-proof --label reopen \
  'wait:loaded.' "send:'f'" "wait:Managed" "send:'4'" 'wait:Preview generated file' "send:'v'" \
  'wait:font-size = 18' 'wait:color = dark' 'snap:preview' "send:'\x1b'" 'wait:Files / Generated'
python3 "$drive" tui generated-setup-proof --label edit --size 28 140 \
  'wait:loaded.' "send:'f'" "wait:Managed" "send:'4'" 'wait:Edit generated file' "send:'e'" 'wait:Open in editor' \
  "send:'\x1b'" 'wait:Enter Continue' "send:'\r'" 'wait:Input: size' \
  "send:'\x7f\x7f22'" "send:'\x1b'" 'wait:Enter Review' "send:'\r'" 'wait:font-size = 22' \
  'wait:y Save generated file' "send:'y'" 'wait:Manifest change completed.' \
  'snap:saved' 'click:Enter Done' 'wait:Files / Generated'
python3 "$drive" cli generated-setup-proof --label cli -- \
  --json --repo @REPO files preview-generated editor
(
  eval "$(python3 "$drive" env generated-setup-proof)"
  cmp "$DORT_EVIDENCE/home-before.txt" "$HOME/.editor.conf"
  python3 - "$DORT_REPO/dort.toml" <<'PY'
import sys, tomllib
with open(sys.argv[1], 'rb') as manifest:
    [file] = tomllib.load(manifest)['files']
assert file['id'] == 'editor'
assert file['target'] == '~/.editor.conf'
assert file['template'] == 'font-size = {{ size }}\ncolor = dark\n'
assert file['inputs'] == {'size': '22'}
PY
  cp "$DORT_REPO/dort.toml" "$DORT_EVIDENCE/after-edit.toml"
)
python3 "$drive" cleanup generated-setup-proof
```

## Deploy a generated file

Use the first fixture above, with `permissions = "0640"` in the mapping. Leave `$HOME/.editor.conf` missing. Run this before the fixture creates the existing destination.

```sh
python3 "$drive" tui generated-preview --label deploy-cancel \
  'wait:loaded.' "send:'f'" "wait:Managed" "send:'4'" 'wait:Preview generated file' "send:'v'" \
  'wait:Review deployment' "send:'\r'" 'wait:Review changes' 'snap:review' \
  "send:'\x1b'" 'wait:Review deployment' "send:'\x1b'" 'wait:Files / Generated'
(
  eval "$(python3 "$drive" env generated-preview)"
  test ! -e "$HOME/.editor.conf" && test ! -L "$HOME/.editor.conf"
)
python3 "$drive" tui generated-preview --label deploy \
  'wait:loaded.' "send:'f'" "wait:Managed" "send:'4'" 'wait:Preview generated file' "send:'v'" \
  'wait:Review deployment' 'click:Review deployment' 'wait:Review changes' \
  "send:'\x1b[F'" 'wait:y Deploy generated file' 'snap:approved' "send:'y'" \
  'wait:Generated file deployed.' 'snap:deployed'
(
  eval "$(python3 "$drive" env generated-preview)"
  printf 'font-size = 18\n' | cmp - "$HOME/.editor.conf"
  python3 -c 'import os, stat, sys; assert stat.S_IMODE(os.stat(sys.argv[1]).st_mode) == 0o640' "$HOME/.editor.conf"
)
```

Reopen the preview. It should say **Up to date**. Change `size` to `24` in the manifest. Reopen the preview and check **Update available** while the local file still contains `font-size = 18`. Change the local permission mode to `0600` and check **Local permissions changed**. Restore the mode, change the local contents, and check **Local edits**. Move the local file aside and check **Local file deleted**. Run `dort files preview-generated editor` again with `--json` and check `drift_status`. **Review deployment** is absent and `dort --dry-run files deploy-generated editor` refuses to recreate the file. Confirm the file is still absent and clean up the run.

## Update a deployed file

Deploy the fixture above before changing it locally. Change `size` to `24` and `permissions` to `"0600"` in `dort.toml`. In Files → Generated, open the preview and wait for **Update available**.

```sh
python3 "$drive" tui generated-preview --label update-cancel \
  'wait:loaded.' "send:'f'" 'wait:Managed' "send:'4'" 'wait:Files / Generated' \
  "send:'v'" 'wait:Update available' "send:'\r'" 'wait:Review generated update' \
  'snap:review' "send:'\x1b'" 'wait:Files / Generated'
(
  eval "$(python3 "$drive" env generated-preview)"
  printf 'font-size = 18\n' | cmp - "$HOME/.editor.conf"
  python3 -c 'import os, stat, sys; assert stat.S_IMODE(os.stat(sys.argv[1]).st_mode) == 0o640' "$HOME/.editor.conf"
)
python3 "$drive" tui generated-preview --label update \
  'wait:loaded.' "send:'f'" 'wait:Managed' "send:'4'" 'wait:Files / Generated' \
  "send:'v'" 'wait:Update available' 'click:Review update' 'wait:Review generated update' \
  "send:'\x1b[F'" 'wait:y Update generated file' 'snap:approved' \
  'click:y Update generated file' 'wait:Generated update recorded.' 'snap:updated'
(
  eval "$(python3 "$drive" env generated-preview)"
  printf 'font-size = 24\n' | cmp - "$HOME/.editor.conf"
  python3 -c 'import os, stat, sys; assert stat.S_IMODE(os.stat(sys.argv[1]).st_mode) == 0o600' "$HOME/.editor.conf"
)
```

Check the retained file named in the result still contains `font-size = 18`. Edit the destination and reopen the preview. Confirm **Local edits** appears and **Review update** is absent.

## Replace or recreate after local changes

Open the preview of a deployed file after editing its contents and permissions. Choose **Review replacement**. Confirm the review names both changes and shows the exact diff and mode. Press Esc and confirm the local file did not change. Reopen the review, press End, and choose **Replace generated file**. Confirm the result's private path contains the original bytes and mode, and the destination contains the reviewed output and mode.

Move the destination aside in the disposable HOME. Reopen the preview and choose **Review recreation**. Press End and choose **Recreate generated file**. Compare the recreated file's contents and mode with the review. Only the replacement has a retained prior file. Clean up the run.

## Use Jinja and host values

In a blank disposable repository, open **Files → Generated → New generated file**. Set ID `prefs` and destination `~/settings`. Paste this text with a final newline:

```jinja
theme=[{{ inputs.theme }}]
{% if host.os is defined %}{% for item in [host.os, host.arch] %}{{ item }};{% endfor %}{% endif %}{% if false %}{{ inputs.optional }}{% endif %}
```

Press Esc to leave Template, then Enter to continue. Leave `inputs.optional` unset. Enter `dark` for `inputs.theme` and enable `host.os` and `host.arch`. Review and save. Check that approving the manifest does not create the destination.

Open the saved preview and choose **Review deployment**. Confirm that `inputs.theme` comes from `dort.toml` and the two host values come from **this host**. Approve and compare the file to `theme=[dark]\n<os>;<arch>;\n`, using the exact values from the review. Confirm the same output and value sources with `dort --json files preview-generated prefs`. Clean up the run.

## Use a machine-local input

In a blank disposable repository, create a generated file named `prefs` with destination `~/settings` and template `editor=[{{ local.editor }}]`. Press Esc, then Enter to continue. Press Space to declare `local.editor`, then press Esc and Enter to review. Press End and choose **Save declaration only**. Keep a copy of `dort.toml`; the destination should be absent.

Open **Local inputs** (`l`). Set `editor` to `vim`. Cancel the first review and check `dort --json files local-inputs prefs` still reports a null value. Reopen and save the value. Preview and deploy. Check the destination contains `editor=[vim]` and the preview lists **local settings on this machine** as the source.

Use **Clear** (`F6`) and confirm the value is unset. Set it to `nano` and check **Update available** in the preview. Compare `dort.toml` against the saved copy and check the deployed file still contains `editor=[vim]`. Clean up the run.

## Manage repository template files

In a disposable repository, create `templates/editor.jinja` with 40 lines and declare it as a template `source`. Also declare a template source outside `templates/`. In **Files**, choose **Templates** (`5`). Check both reference counts. Open the external-to-`templates/` source and confirm it is read-only.

Open `templates/editor.jinja`, choose **Edit template file**, and append a line. Press Esc to leave the field. Try to quit and choose **Keep editing**. Open review, read to the end, and approve. Compare the edited file and both retained copies in the result against the expected bytes. Check that `dort.toml` and the Home destination did not change.

Choose **New template file** (`s`). Create `templates/new.jinja`, then compare the approved text and mode `0644` on disk. Check that the path is absent from **Templates**, **Existing template file** in the generated-file draft, and `dort files templates list`. Check that `dort manifest check` names it as unreferenced and `dort files templates show templates/new.jinja` reads it by path. Clean up the run.

Run this once against a repository with no `templates/` folder. The review names `Create folder: templates | permissions 0755` before the file, and approval makes both. The folder is `drwxr-xr-x`. For the refusal, open the review and create `templates/` from another shell before pressing `y`; Dort refuses without writing the file. The test harness cannot inject that step, so the unit test holds it.

## Delete a template file

In a disposable repository, create `templates/unused.jinja` with three lines and `templates/used.jinja` declared as a template `source`. In **Files → Templates** (`5`), select the referenced row and press **Delete** (`d`). Confirm the error names the mapping ID and leaves the file in place.

Run `dort --dry-run files templates delete templates/unused.jinja`. Check that the review shows the path, `Mappings declaring this path: 0`, the retained path, and the escaped text. Confirm the file is still there. Run `dort --yes files templates delete templates/unused.jinja`. Confirm the original is gone and the retained path holds the same bytes in a `0700` folder.

## Reference an existing template file

In a disposable repository, create `templates/editor.jinja` containing `font={{ size }}`. Declare it as the `source` of a generated mapping with a different ID and destination from the draft below. In **Files → Generated**, choose **New generated file**. Set ID `prefs` and destination `~/settings`. Tab to **Template content**, press Space, and choose **Existing template file**. Check that `templates/editor.jinja` appears once with `1 mapping`, then select it. Continue, set `size` to `18`, and review. The review names the template file and shows `font=18`. Save and check that `prefs` uses the same source, that the template file is unchanged, and that `~/settings` does not exist. Check that the template now shows `2 mappings` in **Templates** and `dort files templates list`.

When you edit this mapping, the source picks and the manifest write are separate effects; a source change between review and approval blocks the save.

## Create a template file and mapping together

On a repository with no `templates/` folder, open **Files → Generated → New generated file**. Set the ID and destination. On **Template content**, press Space to open the picker, Esc back, then Space again for **New template file**. Type `editor.jinja` after the prefilled `templates/`, Tab to Template, and enter `font={{ size }}`. Continue, set `size` to `18`, and review. The review names the folder, the file, its `0644` mode, the mapping, and `font=18`.

Approve and check that `templates/` is `0755`, the file is `0644` with the reviewed bytes, `dort.toml` references it, and the Home destination is absent. Deploy from the preview and compare the written file with `font=18`. Clean up the run.

## Convert a managed link

In a disposable run, write `font=18` to `~/.editor.conf` and adopt it with `files add --id editor --source files/editor.conf`. In **Files → Managed**, select the mapping and press `c`. The review lists removal of `files/editor.conf` after the mapping changes. Press Esc and confirm the link, source, and `dort.toml` are unchanged.

Reopen the review and choose **Convert to generated file**. Verify the destination is a regular file and `templates/editor.jinja` matches the original bytes. Check that `templates/` is `0755`, `dort.toml` uses `mode = "template"` and `source = "templates/editor.jinja"`, and `files/editor.conf` is gone. If you committed the adopted file first, `git status --short` shows its deletion.

A source containing `{{` refuses with the line number and changes nothing, for example `Line 2 of the source contains {{`. Clean up the run.

## Resume before source removal

In another disposable run, launch `dort --yes files convert-generated editor` under LLDB. Set a source breakpoint on the first line of `Intent::ensure_source_cleanup` in `convert.rs`. Kill the process at the breakpoint. Verify the manifest uses the template and the old source still exists. Run `dort recovery recover-conversion --dry-run`, then approve with `dort --yes recovery recover-conversion`. Check that the old source is gone and the template and destination still match the original bytes. Run the recovery preview again and confirm there is no pending conversion. Clean up the run.

## Conversion review style and refresh

After converting a link, the **Converted** result appears immediately and **Files → Generated** lists the new mapping without restarting Dort. The conversion review shows labelled fields, an **Effects:** list, and colored `OLD`/`NEW`/`SAME` diff lines, and **y Convert to generated file** is available without scrolling to the end. Press Esc in the review to cancel: nothing is written.

## Gotchas

- Exit the draft with Esc before the harness sends `q`. A focused field treats `q` as text.
- Save updates the manifest, not the destination. Edit file-backed templates in their source files.
- To test **Open in editor**, pass `--visual COMMAND` to `drive.py tui`. Use a script that checks its standard streams are terminals, writes template text to the final argument, and exits. Press F5 (`\x1b[15~`). Verify the new text appears in the draft before saving and that the temporary file is gone after the editor closes.
- Use one mapping in the fixture so Generated starts on the template.

# Generated files and templates

[User guide](README.md) · [Command reference](commands.md)

Generate a regular home file from a repository template when the configuration differs slightly between machines. For example, you can share a Git configuration structure and supply different non-secret email addresses, or render this machine's hostname into a settings file.

Dort renders Jinja templates with three input sources:

| Input | Example | Stored in |
| --- | --- | --- |
| Shared | `{{ inputs.theme }}` | Manifest, committed to Git |
| Host | `{{ host.hostname }}` | Observed on this machine |
| Local | `{{ local.email }}` | Local Dort settings, outside Git |

Choose a disposable, absent destination under HOME for the first example. Keep credentials out of all of these inputs; use [Secrets](secrets.md) for private files. A generated mapping creates a regular file only when you approve deployment.

## Choose the action

| Desired outcome | Action |
| --- | --- |
| Record or edit a template | Save generated file / Edit generated file |
| View the proposed output | Preview generated file |
| Deploy to a missing, unrecorded destination | Deploy generated file |
| Source has changed but the deployed output is intact | Update generated file |
| Existing contents or permissions differ, or target is unrecorded | Review replacement |
| Previously deployed target was deleted | Review recreation |
| Stop managing the configuration | Delete generated file (leaves the actual file) |

Bulk file and environment apply leave generated targets alone.

## Interactive interface

### Generated files

1. Open **Files → Generated** (`4`) and choose **New generated file**. Enter a **File ID** and a **Home destination**. Use `Tab` to move between fields. Add the text in **Template**. For a first file, try `machine = {{ host.hostname }}`. Keep **Template content** set to **In dort.toml**.
2. Press `Esc` to leave the template field, then choose **Continue**. If Dort asks for inputs, fill in the values you need and choose **Review generated file**. For the hostname example, **Continue** opens the review directly. Check the resolved values and output. Approve **Save generated file**. Saving the declaration leaves your home files alone. Choose **Done** to return to **Generated**.
3. Select the saved row and choose **Preview generated file** (`Enter`). Check the values, output, and destination status. Create the destination's parent folder before deploying. Use a destination that does not exist yet.
4. Press `Enter` for **Review deployment**. Check the destination, permissions, and escaped output. Scroll to the end and approve **Deploy generated file**. The result names the file Dort wrote. General **Apply** does not deploy generated files.

If the destination already exists without a deployment record, the preview reports **Unrecorded existing file** and offers **Review replacement** for its contents and permissions. Keep the existing file or choose another destination instead.

### Update or remove a generated mapping

Open a saved row with **Preview generated file**. If the template changed and the local file still matches the previous deployment, **Update available** appears. Press `Enter` for **Review update**. Read the permissions and the `OLD` and `NEW` lines before approving **Update generated file**.

Local changes take precedence over template changes. Press `Enter` for **Review replacement** for local edits, changed permissions, or an existing destination file without a deployment record. The review shows the detected status, current permissions, proposed permissions, exact old and new contents, and the private path where Dort keeps the old file. When Dort has no record, last deployed permissions read `None recorded`. If you approve, Dort keeps the previous file at the private path in the review and records the deployment. For a tracked deletion, press `Enter` for **Review recreation**. Dort creates the file only if the destination is still missing and its parent folder exists. Press `Esc` to leave the local state alone.

If an update, replacement, or recreation stops, keep any files in place and open **Review generated recovery** in **History → Interruptions**. Recovery checks the destination and private paths. It never creates or replaces the file.

To stop managing the generated file, choose **Delete generated file** (`d`) on its row. The review names the home file and any template file. Both stay in place. Dort removes only the mapping and names the private copy of the previous manifest.

### Template text and inputs

Use **Edit generated file** (`e`) to edit a saved declaration. The template field takes `Enter` as a newline. Press `Esc` before continuing. Use **Open in editor** (`F5`) for an external editor. Set `VISUAL` or `EDITOR` to a command that waits for the file to close, such as `VISUAL='code --wait'`. The editor gets a temporary draft. Save and close it to return to Dort.

Use **Template content** to keep a short template **In dort.toml**, choose an **Existing template file**, or create a **New template file** under `templates/`. **Existing template file** lists files already used by generated mappings. To use a standalone `.jinja` file directly under `templates/`, choose **New template file** and enter the same name and text. Dort reviews only the mapping if the existing file matches and has mode `0644`.

For a new file, read both the template write and the mapping in the review. The new file has mode `0644`. If only the file is written, Dort names its path. Approving the same draft again saves the mapping alone.

Templates use Jinja. Use `{{ name }}` or `{{ inputs.name }}` for values shared in the manifest. **Host values** (`i`) lists the `host.*` values Dort reads on this computer without setup. See [Jinja templates](manifest.md#jinja-templates) for syntax, values, and size limits.

For `{{ local.name }}`, select the name on the input form with `Space` to declare it. **Save declaration only** lets you save if a local value is still missing. On the saved row, open **Local inputs** (`l`). Select a name and press `Enter` to set it. Blank sets an empty string. **Clear** (`F6`) unsets it. Review and approve the change, then preview the output again. Local inputs stay on this machine. Keep secrets out of them.

### Repository template files

Press `5` in **Files** to open **Templates**. The list shows files used by generated mappings, how many mappings use each file, and whether you can edit it. Wide terminals read the selected source on the right; `Tab` moves focus, the arrow keys scroll, and `Esc` returns to the list. Press `Enter` to view the selected source full screen without rendering it. Narrow terminals show the source after `Enter`. Template text colors Jinja tags. **Read only** files can be viewed but not edited here.

**Host values** (`i`) lists the `host.*` values Dort reads on this computer without setup.

Press `n` for **New template file**, or press `Enter` in an editable source view to edit the selected file. A standalone file appears in **Templates** once a generated mapping uses it. For a new file, enter a repository-relative path such as `templates/editor.jinja`. When `templates/` is missing, the review creates it first with mode `0755`. A subfolder you name must already exist. Dort edits only `.jinja` files under `templates/`.

**Delete template file** (`d`) refuses files that a mapping still uses and names those mappings. To delete an unused file, give its path to `dort files templates delete`.

Use `Tab` to move between fields. In **Template**, `Enter` adds a line. Press `Esc` to leave the field, then `Enter` to review. Read the escaped source and scroll to the end before pressing `y`. Saving leaves mappings and Home files unchanged. An edit shows the private paths where Dort kept the reviewed and replaced copies. Keep secrets out of template files.

Choose **Open in editor** (`F5`) in the template field to edit the draft in `VISUAL` or `EDITOR`. The editor gets a temporary copy, and only the draft changes. Save and exit the editor to return to the field.

## Convert a live link to a generated file

Use this when you want to start templating a previously adopted configuration. Select a supported live mapping in Managed and choose **Convert to generated file**. Inspect Review conversion carefully: Dort creates a template, changes the manifest mapping and replaces the home link with a regular generated file. Review the actual paths, before/after content, permissions and whether the original repository source will be removed (a source still in use by other mappings is protected).

```sh
dort files convert-generated editor-settings --dry-run
dort files convert-generated editor-settings
```

Use the existing live mapping ID. Correct any reported blockers before conversion. If the operation stops, use [reviewed conversion recovery](commands-recovery.md#command-reference), not a new conversion. Once complete, edit the generated mapping/template as needed.

## CLI

### List, view, or change template files

```sh
dort files templates list
dort files templates show templates/editor.jinja
dort --dry-run files templates create templates/editor.jinja --from ./draft.jinja
dort --yes files templates create templates/editor.jinja --from ./draft.jinja
dort --dry-run files templates edit templates/editor.jinja --from ./draft.jinja
dort --yes files templates edit templates/editor.jinja --from ./draft.jinja
dort --dry-run files templates delete templates/editor.jinja
dort --yes files templates delete templates/editor.jinja
```

`list` shows files used by generated mappings. To find unused files, run `dort manifest check`. Use the file's path with `show`, `edit`, or `delete`.

Use a regular UTF-8 file for `--from`. Keep secrets out of the proposed text. When `templates/` is missing, `create` makes it with mode `0755` first. A named subfolder must already exist. `delete` refuses a file that any mapping uses and moves the file to private state instead of unlinking it. Review with `--dry-run`, or omit `--yes` in a terminal to review and confirm. `--json` gives the exact text for `show` and `--dry-run`. If a write needs attention, inspect the template and any retained copy before retrying.

### Preview a generated file

```sh
dort --repo PATH files preview-generated editor-settings
dort --repo PATH --json files preview-generated editor-settings
```

Renders the template with its declared inputs. If Dort recorded the deployment, the status distinguishes template changes from local edits, permission changes, and deletion. A file over 128 KiB or one that cannot be read safely stays unverified. Dort never reads the contents of an unrecorded destination. JSON includes the status, proposed text, and resolved values with their sources. No files are written.

### Read or change local inputs

```sh
dort files local-inputs editor-settings
dort --dry-run files set-local-input editor-settings editor vim
dort --yes files set-local-input editor-settings editor vim
dort --yes files clear-local-input editor-settings editor
```

Use the registered repository and the declared name without `local.`. Use `--repo PATH` to select another registered repository. Pass `''` to set an empty string. Clearing unsets the value and keeps its declaration. These commands leave the manifest and generated file in place. JSON reads and dry runs show the selected values; write results report only what changed. Never pass secrets as values.

### Deploy a generated file

```sh
dort --dry-run files deploy-generated editor-settings
dort files deploy-generated editor-settings
dort --json --dry-run files deploy-generated editor-settings
dort --json --yes files deploy-generated editor-settings
```

Review the destination, permissions, resolved inputs, and exact rendered output before confirming. Use a registered repository. JSON and nonterminal writes require `--yes`.

First deployment creates one regular file at a missing path below HOME. Create the destination folder first. Dort refuses symlinks, shared writable folders, protected paths, inactive profiles and files with tool requirements. The default mode is `0600`. The mode cannot grant group or other users write access.

A successful first deployment records what Dort wrote. If recording fails, Dort leaves the file in place and warns that future previews may not be able to verify it. A pre-existing file without a record stays untouched, even if it matches the template. If you delete a recorded file, first deployment cannot recreate it. Bulk file apply and environment apply do not deploy templates.

### Update a generated file

```sh
dort files update-generated editor-settings --dry-run
dort files update-generated editor-settings
dort --json --dry-run files update-generated editor-settings --profile dev
dort --json --yes files update-generated editor-settings --profile dev
```

Dort updates only a file that still matches its last deployment. Read the resolved inputs, permission changes, escaped content changes, and final newline status. If the full review cannot fit, split the change into smaller steps. JSON and nonterminal writes require `--yes`. A dry run cannot approve a later write.

The update replaces the file and keeps the previous file in a private folder beside it. Dort reports the path. The destination filesystem must support exchanging the two files. A local edit, permission change or deletion prevents an update.

### Replace or recreate a generated file

```sh
dort files replace-generated editor-settings --dry-run
dort files replace-generated editor-settings
dort files recreate-generated editor-settings --dry-run
dort files recreate-generated editor-settings
```

`replace-generated` requires local edits, changed permissions, or an existing destination file without a deployment record. Read the detected status, escaped comparison, permission changes, and private path. For an unrecorded existing file, preview reports **Unrecorded existing file**, the review shows current permissions, proposed permissions, and `None recorded` for last deployed permissions, and approval records the deployment so later previews report **Up to date**. Dort refuses sensitive content, unreadable or unsafe targets, and concurrent changes. On success Dort keeps the exact existing file at the private path and adds it to saved copies. As with an update, the filesystem must support exchanging files. `deploy-generated` still creates only missing files, and `update-generated` and `recreate-generated` still require a deployment record.

`recreate-generated` requires a tracked deletion and an existing, safe destination folder. Read the exact escaped output and permissions. Dort leaves any file that appears at the destination untouched. The filesystem must support moving a file without replacing an existing one.

JSON and nonterminal writes require `--yes`. A dry run never writes or approves a later run.

### Delete a generated mapping

```sh
dort files delete-generated editor-settings --dry-run
dort files delete-generated editor-settings
dort --json --dry-run files delete-generated editor-settings
dort --json --yes files delete-generated editor-settings
```

Removes one `mode = "template"` mapping from `dort.toml`. The deployed Home file and the template file stay in place, and the deployment record keeps the file, so adding the same mapping again finds it. Dort refuses a link or secret mapping, an unregistered repository and a manifest that changed since the review. Read the review, then approve. The result names the deployed file, the template file and the private copy of the previous manifest.

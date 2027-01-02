# Manifest guide

The manifest defines the environment you want to share: file mappings, tools, profiles, generated files and encrypted secret declarations. Use the forms in Dort or edit `dort.toml` directly, then validate the resulting document.

This reference describes the current schema. For the mental model and a practical walk-through, see [repositories](repositories.md) and the [quick start](first-dotfile.md). Each fenced TOML example is a fragment unless it explicitly contains a complete manifest; combine fragments only when the IDs and profile references are compatible.

`schema = 1` is the manifest format version. Unknown fields, duplicate IDs, invalid paths and broken references are errors.

**Check manifest** also lists unreferenced files in dotfile source folders. Sources for every profile and operating system, repository templates, and encrypted secrets count as references. The list skips untracked files that Git ignores. These warnings leave the manifest valid. Review each path before deleting a file outside Dort. Folders that cannot be checked appear as scan warnings.

## Files

```toml
schema = 1

[[files]]
id = "editor"
source = "files/editorrc"
target = "~/.editorrc"
mode = "link"
```

- `id`: unique name for this mapping.
- `source`: file inside the repository. No absolute paths, `..`, `.git` or `dort.toml`.
- `target`: a path under your home folder. Dort saves new and changed file mappings as `~/...` so they work across computers. Existing absolute paths must be under your current home folder. Targets cannot overlap each other, the repository, or Dort’s config and state folders.
- `mode`: `link` or `template`. Use `template` to preview generated files and deploy them.
- `profiles`: defaults to `["base"]`. An empty list is invalid.
- `requires`: tool IDs this file needs. Missing or unverified prerequisites block the file plan.
- `permissions`: links do not take one. Templates default to `"0600"` for first deployment; the mode cannot grant group or other users write access. Secrets require `"0600"`.

Use platform-specific sources when needed:

```toml
[files.overrides]
macos = "files/macos/shellrc"
linux = "files/linux/shellrc"
```

Symlinks, directories, hard links and special files cannot be adopted as ordinary files.

### Generated files

```toml
[[files]]
id = "editor-settings"
template = "theme = {{ theme }}\n"
target = "~/.config/editor/settings.conf"
mode = "template"
inputs = { theme = "dark" }
```

Dort renders `theme = dark` followed by a newline. Use `template` for text in `dort.toml`, or use `source` to point to a UTF-8 file in the repository. An inline template cannot use `source` or platform source overrides.

All templates use Jinja. Input names use ASCII letters, digits, and underscores and start with a letter or underscore. Inputs are strings and are not expanded again. Keep secrets out of templates and inputs. Dort refuses content that looks like credentials.

If you used an older literal template, review its output before deploying. Jinja now interprets `{%` and `{#` in template text. `true`, `false`, and `none` are Jinja values; use `inputs.true`, `inputs.false`, or `inputs.none` to read manifest inputs with those names. Dort ignores the old `syntax` key.

Dort still reads the older `recipe` key. Use only one spelling. Saving an edit writes `template`.

Limits: 64 KiB per UTF-8 template, 16 KiB per input value, and 128 KiB of rendered text.

#### Jinja templates

A template reads three kinds of value:

| Write | Source | Stored in |
| --- | --- | --- |
| `{{ name }}` or `{{ inputs.name }}` | `inputs` in `dort.toml` | Git, shared by every machine |
| `{{ host.os }}` | This computer, on every template | Nothing, read at review time |
| `{{ local.name }}` | Private settings for this machine, after you list `name` in `local_inputs` | Dort's local state only, never Git |

`{{ name }}` is a shorthand for `{{ inputs.name }}`. Host values need no declaration. Store only local names in the manifest. Set non-secret values in [Files / Generated](commands-generated.md#generated-files).

```toml
[[files]]
id = "editor-settings"
mode = "template"
target = "~/.config/editor/settings.conf"
inputs = { theme = "dark" }
template = '''
{% if host.os == "linux" %}
{% for value in [inputs.theme, "compact"] %}
option = {{ value }}
{% endfor %}
{% endif %}
'''
```

| Template name | Value |
| --- | --- |
| `host.os` | `linux` or `macos` |
| `host.arch` | `x86_64`, `aarch64` or `s390x` |
| `host.user` | Effective OS account name |
| `host.hostname` | OS hostname |
| `host.home` | Home directory Dort uses |
| `host.config_home` | Configuration base without Dort's subfolder |

Jinja supports `if`, `elif`, `else`, and `for` over short lists. Use `is defined` before reading an optional value. A missing value stops the render only if the template tries to use it. Use `upper_ascii` and `lower_ascii` for text filters. Templates cannot read arbitrary environment variables or include other files.

## Secrets

Each private file is stored as a `[[secrets]]` entry:

```toml
[[secrets]]
id = "credentials"
target = "~/.config/my-app/credentials"
```

The ID gives the encrypted file its name (`secrets/credentials.age`). The target must start with `~/` and cannot overlap other managed files. See [Secrets](secrets.md) to register or deploy a secret.

## Profiles

```toml
[profiles]
available = ["dev", "macos", "linux"]
default = ["base"]

[profiles.platform]
macos = ["macos"]
linux = ["linux"]
```

`base` is always active. Other names must appear in `available`.

Effective profiles combine base, manifest defaults, platform profiles, local choices and `--profile` flags. A resource is active if any of its profiles is active. Dependencies must also be active.

Tools use one install rule on every host. Only file overrides and profile selection use platform keys.

## Tools

```toml
[[tools]]
id = "git"

[tools.install]
provider = "brew"
package = "git"
```

This only describes the tool. Checks and installs come from a separate command. `provider` names the package manager. Older declarations may include a `binary` line. Dort ignores it, and editing the declaration removes it.

Package managers:

- `brew`: Homebrew. Version may be omitted or `latest`.
- `npm`: npm. Version may be default/latest or exact. Installing needs an exact version and a local Node installation.

npm example with an optional explicit Node prerequisite:

```toml
[[tools]]
id = "node"

[tools.install]
provider = "brew"
package = "node"

[[tools]]
id = "formatter"
requires = ["node"]

[tools.install]
provider = "npm"
package = "prettier"
version = "3.3.3"
```

`requires` must name declared tools, and cycles are refused. Choose Node and the npm install location in **Tools / Settings** on each host. Node need not be declared. Older `runtime_tool` fields are ignored and removed when edited. Add an explicit `requires` entry to preserve installation ordering if needed.

## Scripts

Scripts are Git-tracked shell files under `scripts/`. Choose **Scripts (k)** to create and edit source files, manage declarations, review execution, or open attempt history. Track created source files with Git. In the declaration form, select constrained values with the pickers; use Space to open or toggle choices and Enter to apply them.

```toml
[[scripts]]
id = "setup-nvim"
source = "scripts/setup-nvim.sh"
description = "Install Neovim plugins"
interpreter = "sh"
profiles = ["base"]
requires = ["neovim"]
requires_files = ["nvim-config"]
args = []
policy = "on-change"
inputs = ["scripts/nvim-settings.conf"]
after = []
timeout_seconds = 300
```

- `id`: unique script ID.
- `source`: a tracked UTF-8 regular file under `scripts/`, up to 1 MiB.
- `description`: optional description.
- `interpreter`: `sh` (default) or `bash`; uses the system shell.
- `profiles`: defaults to `["base"]`.
- `requires`: installed tool IDs; Dort checks package-manager evidence before a run.
- `requires_files`: active, deployed file IDs. Secret files are excluded.
- `args`: up to 64 literal arguments, without shell expansion.
- `interactive`: `true` for terminal input and output. Omitted or `false` captures output with closed standard input. Independent of policy. Terminal output is not captured or exported. Select **Execution** in the TUI declaration form.
- `policy`: `manual` (default) or `on-change`. Automatic selection happens only in an explicitly reviewed environment run.
- `inputs`: up to 16 tracked UTF-8 text files under `scripts/` to copy into the private run snapshot. Changes to their contents make an on-change script pending. Each file is limited to 1 MiB; the combined script and input size is limited to 16 MiB.
- `after`: script IDs that must be up to date before this on-change script can run. Dependencies must also use `on-change`; cycles and missing IDs are invalid.
- `timeout_seconds`: 1–3600, default 300.

See [Run setup scripts](scripts.md) for the workflow and [CLI commands](commands.md#scripts) for exact options. The tool and file IDs in this example refer to other declarations in the same manifest.

## Validate

```sh
dort manifest check --manifest /absolute/path/to/dort.toml --profile dev
dort --repo /absolute/path/to/dotfiles files list --profile dev
dort --repo /absolute/path/to/dotfiles files plan apply --profile dev
```

For a standalone manifest check, pass `--manifest` without `--repo`.

A valid manifest can still produce a blocked plan. Check the reported reason.

Keep plaintext out of the manifest. Use [Secrets](secrets.md) for private files.

## Upgrade from v0.1.0

See [Upgrade and migration](upgrade.md) for the version-specific workflow.

Back up `dort.toml` before upgrading. Keep `schema = 1` and make these changes:

- Rename the `ubuntu` key under `[profiles.platform]` and `[files.overrides]` to `linux`. Profile names and file paths can stay the same.
- Replace the `macos` and `ubuntu` entries under each `[tools.install]` with one rule for all hosts. For example, replace `macos = { provider = "brew", package = "git" }` with `provider = "brew"` and `package = "git"` on separate lines.
- Replace APT and mise rules with a Homebrew or npm rule where one fits. Otherwise, manage the tool separately, remove its declaration and update references to its ID in `requires`.

Run `dort manifest check --manifest /absolute/path/to/dort.toml` before applying changes.

### Repair an unregistered clone

1. Choose **Repair manifest** on the clone result. Opening the draft displays the manifest text.
2. Review the draft suggestions for legacy `ubuntu` keys and single Homebrew or npm rules. Edit the remaining lines. Use **Up/Down** to select a line, **Ctrl-U** to clear it, **Del** to remove it, and **F4** to insert a line.
3. Press **Enter** to validate the draft and open the diff. Read it and confirm **Save repaired manifest**. Dort writes only `dort.toml` and keeps its original contents in a private backup. The Git index, registration, Home files and packages stay untouched.
4. Choose **Review attach** on the repair result to review registration for that folder.

Dort does not choose between competing platform install rules, substitute a manager for APT or mise, or change an unsupported `schema` value. Use a compatible Dort version or migrate the manifest externally if the schema differs. For unsupported managers, choose a supported rule or manage the package separately and update the declaration and its references. Use an external editor for larger files, registered repositories, or files the draft refuses. The guarded TUI write needs the repository and Dort state on the same filesystem.

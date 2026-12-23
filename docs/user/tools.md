# Declare and install tools

Dort keeps a list of the packages you expect in your environment. It checks and installs supported missing packages through Homebrew or npm, leaving the package manager responsible for its own dependency resolution.

A tool is a declaration, not a package installation. Review its check and installation separately.

## Add a Homebrew package

For a simple cross-platform CLI, such as ripgrep:

1. Open **Tools → Declared** and choose **Add declaration** from More.
2. Enter an ID, choose Homebrew as provider, and enter the package name. Leave version at the supported default/latest.
3. Select profiles if appropriate and review Save declaration.

The repository now contains a declaration like this:

```toml
[[tools]]
id = "rg"
[tools.install]
provider = "brew"
package = "ripgrep"
```

This keeps your existing Homebrew installation unchanged.

Declare the same tool from the CLI:

```sh
dort tools declare --declaration '{"id":"rg","install":{"provider":"brew","package":"ripgrep"}}'
```

You need a working, supported Homebrew installation for this provider. Dort uses a current formula rather than pinning an exact Homebrew version. The selected prefix and relevant folders must exist and be safely writable by your account. Dort accepts the usual Homebrew admin group where you belong to it.

## Add an npm CLI

An npm declaration describes a package, not the Node installation. Install Node on this machine using your preferred supported method, such as Homebrew or nvm. You can declare Node as a separate Homebrew tool if you want Dort to install it first, but it is optional.

For an exact npm version:

1. Open **Tools → 4 Settings**. Select npm and press Enter.
2. Use **Choose runtime** (F4) to select a detected Node installation. For an unusual layout, enter the exact Node executable and npm CLI script paths.
3. Use **Choose install location** (F6) to select where the package will live. Review and save.
4. Open **1 Declared**, choose **Add declaration**, select npm, and enter the package and an exact version. Review and save.

The version below is an example of an exact pin, not a recommendation to install that version.

```toml
[[tools]]
id = "formatter"
[tools.install]
provider = "npm"
package = "prettier"
version = "3.3.3"
```

If you also declare a tool that installs Node, set an explicit required tool using the **Dependencies** picker when ordering matters. Install that prerequisite and choose the local Node runtime before refreshing the environment check.

### npm prefix

The npm install location (also called a global prefix) contains the packages and their `bin` commands. A user-owned native Node prefix, such as an nvm installation or an eligible writable Homebrew prefix, can be used. Dort verifies that the chosen location is safe to write and protects Node and npm from replacement.

A read-only location can be checked. To install missing packages there, choose a safe writable location instead. You can use an existing writable directory or a new folder inside your home, such as `~/.npm-global`.

From **Choose install location**, the **Run npm prefix discovery** option reviews a command that asks the selected npm for its native default. Accept the result only if it is the location you intend to use.

If installed commands will not be on PATH, Dort shows the folder to add. For example, if you chose `$HOME/.npm-global`, add its `bin` directory to your shell's PATH and reopen your terminal. Dort leaves PATH and Node version management to you.

Dort invokes npm with lifecycle scripts disabled and refuses unsafe locations. Packages that need lifecycle scripts may require a separate installation. Installed status confirms provider state rather than testing the executable.

## Provider settings

All Homebrew declarations in this repository share one local Homebrew program. All npm declarations share one local runtime and install location. **Tools → 4 Settings** shows both providers, even before you declare tools. The contextual `s` action also opens the selected tool's provider settings.

The saved choices stay on this host. Dort derives the command search path from PATH and existing valid local settings, and includes the selected program's directory. Inspect this path in a check or install review. Saving settings validates paths without running a package manager. Choosing another npm runtime or location leaves older packages where they are; recheck before installing. A successful unambiguous npm check can save the detected selection in a registered repository. If older npm settings disagree, select one runtime and location before checking. Older per-tool Homebrew settings remain until you explicitly save the shared Homebrew program.

## Check and install

In Tools → Declared:

1. Select **Check installed** and review the provider commands, paths and selected packages.
2. Approve the checks. The list now distinguishes installed, missing, different versions and unresolved checks.
3. Choose **Install missing** when you want the current eligible package set installed. Read the full review and confirm.
4. Check again afterward to verify provider state.

Use [Environment](environment.md) when a dotfile depends on a tool.

Queries may run package-manager code, read configuration or change caches. Installs can change shared files and dependencies; Dort does not sandbox them. A stopped install may leave earlier packages in place.

## Import a package you already use

Open **Tools → Installed** and approve the inventory query. Select a reported package and choose Add declaration. Review the generated ID, provider and package, and adjust the version/profile before saving.

The inventory view can report packages even before you register a repository. A declaration needs a repository and its own review.

## Edit or stop managing a tool

In Tools → Declared, edit the existing declaration or remove it. Removal changes the manifest only and keeps the installed package. If other declarations depend on that tool, adjust those references as needed.

If a version differs, use the package manager directly to select an appropriate version, or amend the declaration. Dort does not upgrade, downgrade or uninstall mismatched packages.

## Troubleshoot an installation

Open **Tools → History** and inspect the earlier attempt. An unresolved record records uncertainty rather than authorizing a retry. Close record performs a fresh approved check and acknowledges the result; it does not rerun the installation.

Fix the reported issue and check again before installing. For package-manager detection, exact command options or history details, see [Tool commands](commands-tools.md).

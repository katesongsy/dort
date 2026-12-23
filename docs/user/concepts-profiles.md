# Profiles and tools

You may use the same repository on several machines but want a different selection of tools and files. A profile is a named group of files, tools and scripts. It lets you share the common setup while selecting only the additional parts a machine needs.

## Base and optional profiles

The base profile is always active. An ordinary file, tool or script without an explicit profile selection belongs to base. Add optional profiles for work, personal projects or platforms.

For example:

```toml
[profiles]
available = ["work", "personal", "macos", "linux"]
default = ["base"]

[profiles.platform]
macos = ["macos"]
linux = ["linux"]

[[tools]]
id = "rg"
[tools.install]
provider = "brew"
package = "ripgrep"

[[tools]]
id = "nvim"
profiles = ["personal"]
[tools.install]
provider = "brew"
package = "neovim"
```

Ripgrep is part of the shared selection. Neovim is selected only when the personal profile is active.

Dort combines base, manifest defaults, platform defaults and saved local choices. A per-command `--profile NAME` overrides the local choice for that command. A declaration is selected when any of its listed profiles is active. Required tools must also be selected.

Changing a profile choice changes which declarations Dort plans to manage. Existing home links and packages remain in place even when they are no longer selected.

## Tools describe intent

A tool declaration identifies the provider, package and version requirements. Dort supports Homebrew and npm. A declaration does not install a package.

A package-manager check reports whether the provider knows the package at the selected location and version. An installed status is not a guarantee that the binary runs successfully or is first on PATH.

Typical states:

| State | Meaning |
| --- | --- |
| Installed | The selected provider reports the declared package |
| Missing | The package is absent according to the check |
| Version differs | The installed version fails the requirement |
| Couldn't check | Dort cannot determine the status |
| Needs attention | A blocker or uncertain earlier result requires inspection |

Dort installs eligible missing packages after review. Updates, downgrades and uninstalls remain package-manager operations. npm requires an exact version for installation and a local Node/npm selection in **Tools → 4 Settings**. Runtime choices stay on the host; Node does not need to be declared.

## Dependencies

A file can list tools it requires. The environment plan checks prerequisites before changing dependent links. Missing, inactive or unverified tools block dependent file changes. Tool dependency cycles are invalid. Scripts can also require selected tools and deployed files. On-change scripts can depend on earlier on-change scripts. See [Run setup scripts](scripts.md).

See [Manifest schema](manifest.md) for exact declaration fields, [select profiles](profiles-and-tools.md) for local choices and [tools](tools.md) for real setup examples.

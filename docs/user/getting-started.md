# Getting started

Dort takes the environment you use today and turns it into a reusable Git repository. You can manage a single dotfile without changing the rest of your setup, then add tools and profiles later.

## Installation

Choose the method that suits your system. If you already have Homebrew:

```sh
brew install katesongsy/tap/dort
```

Or use the release installer:

```sh
curl -fsSL https://raw.githubusercontent.com/katesongsy/dort/main/install.sh | bash
```

The installer downloads an archive for your platform, checks its checksum and offers to install missing prerequisites. Review those prompts. See [Installation options](installation.md) for platform requirements, manual verification, and how to leave your existing dependencies alone.

For manual downloads, see [prebuilt archives](installation.md#prebuilt-archives) or [Cargo and source installation](installation.md#cargo-or-source).

Check that your terminal can find Dort and Git:

```sh
dort --version
git --version
```

If the installer prints a PATH instruction, follow it before opening Dort.

## Open Dort

```sh
dort
```

You start on **Overview**, where you choose the repository and profiles for this session. Use **Create or attach** to start working with a local repository, or **Clone repository** to register an existing Dort setup from a supported source.

Press `F1` for help on the current screen. The [TUI reference](tui.md) explains the keys if you need them.

## What would you like to do?

- [Quick start: your first environment](first-dotfile.md) if you are starting from scratch.
- [Use your setup on another machine](another-machine.md) if you already have a configured Git repository.
- [Declare and install tools](tools.md) to add your package choices.
- [Understand the repository model](repositories.md) before managing files you care about.

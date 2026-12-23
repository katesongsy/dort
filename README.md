# Dort

**Your development environment, everywhere.**

Dort describes a development environment in Git: dotfiles, profiles, tools and setup scripts. It reconciles that description without replacing Git or your package manager.

## Status

Experimental, pre-1.0. Supported hosts: **macOS, Linux and WSL** on x86_64 or ARM64, and Linux on IBM Z (s390x). Prebuilt Linux archives need glibc 2.39+ (Ubuntu 24.04 or newer).

Working today:

- Local repository create/attach, manifest checks and profiles.
- Discover, adopt, link, keep and remove regular files with history and recovery.
- Generate files from Jinja templates with manifest inputs, private machine-local values and six host values. Preview, deploy, update, replace and convert, with drift detection.
- [Age-encrypted secrets](docs/user/secrets.md) with reviewed editing, deployment and encrypted backups.
- Git status and diff, plus [reviewed updates to pinned files](docs/user/sync.md).
- Homebrew and npm tool checks, missing-tool installs and host-local provider settings.
- [Manual and on-change setup scripts](docs/user/scripts.md) with explicit reviews and local attempt history.
- CLI and TUI workflows for the supported tasks.

## Install

[GitHub Releases](https://github.com/katesongsy/dort/releases) provide native archives with SHA-256 checksums. Rust is not required.

Script:

```sh
curl -fsSL https://raw.githubusercontent.com/katesongsy/dort/main/install.sh | bash
```

The script picks the archive for your host, checks its SHA-256, offers to install missing Homebrew, Git and Node.js, and installs `dort` into `/usr/local/bin` or `~/.local/bin`. On s390x it skips Homebrew and prints the Git and Node.js install commands.

Homebrew:

```sh
brew install katesongsy/tap/dort
```

Cargo:

```sh
cargo install dort --locked
```

Cargo builds need Rust **1.99.1**. See [installation options](docs/user/installation.md) for release archives and checksum verification.

After installing, [manage your first file](docs/user/first-dotfile.md).

## Documentation

- [User guide](docs/user/README.md)
- [Install and open Dort](docs/user/getting-started.md)
- [Reproduce an environment](docs/user/environment.md)
- [Run setup scripts](docs/user/scripts.md)
- [Manifest guide](docs/user/manifest.md)
- [Command reference](docs/user/commands.md)
- [Safety and troubleshooting](docs/user/safety.md)
- [Changelog](CHANGELOG.md)

See [Contributing](CONTRIBUTING.md) to report bugs, suggest features, or open a pull request. Use the [security policy](SECURITY.md) to report vulnerabilities privately.

Contributor notes:

- [Architecture](ARCHITECTURE.md): boundaries, data flow and safety limits.
- [Design guide](docs/design-system.md): shared TUI principles.
- [Validation](docs/validation.md): commands, fixtures and evidence limits.
- [Release mechanics](docs/releases.md): authorization, tooling and artifacts.
- [Agent rules](AGENTS.md): working agreements and checks.

## Development

From the repository root, with Rust 1.99.1:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
python3 scripts/test.py full
cargo build --workspace --locked
python3 scripts/check-docs.py
python3 scripts/check-prose.py
python3 scripts/check-tui-style.py
python3 scripts/test-terminal.py
git diff --check
```

`python3 scripts/test.py` runs focused unit checks. Choose `npm`, `tools` or `ui`; use `--list` to see commands. `full` builds once and runs every test in its own process with a private temporary directory.

## License

[MIT](LICENSE), copyright (c) 2026 Kate Song.

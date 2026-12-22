# Installation options

[Install and open Dort](getting-started.md)

Dort runs on macOS, Linux, and WSL. Repository workflows need a trusted Git executable on PATH.

## Script

Use the installer to get the latest release:

```sh
curl -fsSL https://raw.githubusercontent.com/katesongsy/dort/main/install.sh | bash
```

The script detects your host, offers to install missing prerequisites, verifies the release SHA-256 and installs `dort` into `/usr/local/bin` when that is writable, otherwise `~/.local/bin`. It prints the export line when the install directory is missing from PATH. Answers come from the terminal, so piping the script into `bash` works. On s390x, Homebrew is not available, so the script prints the Git and Node.js install commands instead of offering them.

| Option | Effect |
| --- | --- |
| `--tag TAG` | Install a specific release, for example `v0.2.0`. Default: the latest release. |
| `--install-dir DIR` | Install `dort` into `DIR`. |
| `--yes` | Accept every prerequisite install. |
| `--skip-deps` | Leave Homebrew, Git and Node.js alone. |
| `--version` | Print the installer version. |
| `--help` | Print usage. |

Pass options through the pipe with `bash -s --`:

```sh
curl -fsSL https://raw.githubusercontent.com/katesongsy/dort/main/install.sh | bash -s -- --tag v0.2.0
```

The install needs `curl` or `wget`, and `sha256sum` or `shasum`. The checksum matches the archive against the release `SHA256SUMS` file, which detects a corrupt download.

## Homebrew

The [Dort tap](https://github.com/katesongsy/homebrew-tap) installs a verified release:

```sh
brew install katesongsy/tap/dort
```

This supports macOS 15+ and Ubuntu 24.04+ (glibc 2.39+) on x86_64 and ARM64. On s390x, use the script or a prebuilt archive.

## Prebuilt archives

Download `SHA256SUMS` and the archive for your host from the same [GitHub release](https://github.com/katesongsy/dort/releases):

| Host | Archive ends with |
| --- | --- |
| macOS, Apple Silicon | `aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `x86_64-apple-darwin.tar.gz` |
| Linux, ARM64 | `aarch64-unknown-linux-gnu.tar.gz` |
| Linux, x86_64 | `x86_64-unknown-linux-gnu.tar.gz` |
| Linux, IBM Z (s390x) | `s390x-unknown-linux-gnu.tar.gz` |

Verify the checksum before extracting. Set `archive` to the filename you downloaded:

```sh
archive=dort-v0.2.0-aarch64-apple-darwin.tar.gz
# macOS:
grep -F "  $archive" SHA256SUMS | shasum -a 256 -c -
# Linux:
grep -F "  $archive" SHA256SUMS | sha256sum -c -
```

Use an empty download directory, not an environment repository. Archives contain `dort`, the license, notices and build info.

## Cargo or source

Cargo builds need Rust 1.99.1:

```sh
cargo install dort --locked
```

From a checkout:

```sh
cargo build --workspace --locked
target/debug/dort --version
```

# Dort user guide

Keep your development environment in Git. Dort helps you manage your dotfiles, choose the tools you need, run reviewed setup scripts, and set up another machine with the same configuration. You review what will change before Dort applies it.

Dort runs on macOS, Linux and WSL on x86_64 and ARM64, and Linux on IBM Z (s390x). It is experimental and still evolving. You can start with one configuration file and add more of your setup as you go.

## Start here

- [Install and open Dort](getting-started.md) on your machine.
- [Quick start: your first environment](first-dotfile.md): save a file and a tool declaration in Git.
- [Use your setup on another machine](another-machine.md): select your profiles, review the environment and deploy it.
- [Installation options](installation.md): choose a release, package or source build.

## How Dort works

Your Git repository describes your setup; your home directory is where your applications use it.

```text
~/dotfiles/                         Your home directory
├── dort.toml                      ~/.tmux.conf
└── files/                             │
    └── .tmux.conf ◀───────────────────┘
```

When Dort adopts an ordinary file, it saves the file in the repository and places a symbolic link at its original location. Git tracks the repository copy. Your application keeps using its usual path.

You can also generate machine-specific files from templates, encrypt private files, pin links to a particular Git commit declare the tools you want installed, and run reviewed setup scripts.

Learn the model:
- [Repositories and manifests](repositories.md)
- [Choose a file mode](file-modes.md)
- [Profiles and tools](concepts-profiles.md)
- [Review, apply and recovery](reviews.md)

## Everyday tasks

- [Manage dotfiles](manage-dotfiles.md)
- [Declare and install tools](tools.md)
- [Select profiles](profiles-and-tools.md)
- [Reproduce your environment](environment.md)
- [Run setup scripts](scripts.md)
- [Generate configuration files](commands-generated.md)
- [Manage encrypted secrets](secrets.md)
- [Update your setup from Git](sync.md)

## Reference

- [CLI command reference](commands.md)
- [TUI navigation and controls](tui.md)
- [Manifest schema](manifest.md)
- [Tool commands](commands-tools.md)
- [Git commands](commands-git.md)
- [History and recovery commands](commands-recovery.md)

## Get unstuck

- [Safety and troubleshooting](safety.md)
- [History, backups and recovery](recovery.md)
- [Upgrade and migrate Dort](upgrade.md), including [upgrading from v0.1.0](manifest.md#upgrade-from-v010)

Use Git or Lazygit to stage, commit and push. Dort coordinates the local environment and offers explicit reviews for incoming pinned versions. Keep a separate backup of important files and review unfamiliar repositories before deploying them.

[Start the tutorial →](first-dotfile.md)

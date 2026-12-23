# Repositories, manifests and local state

Your Dort repository is the portable description of the development environment you want. Your actual environment lives on each machine. Dort helps you reconcile them.

## A typical repository

```text
dotfiles/
├── dort.toml
├── files/
│   └── .tmux.conf
├── templates/
│   └── editor.jinja
├── scripts/
│   └── setup-local-bin.sh
└── secrets/
    ├── recipients.txt
    └── credentials.age
```

The folders are examples; the manifest is the authority about which paths a mapping uses.

- `dort.toml` declares files, tools, scripts, profile defaults and encrypted secret mappings.
- Ordinary source files are the contents that your live home links reference.
- Optional templates describe generated configuration files.
- Optional scripts describe extra setup steps and tracked inputs.
- Optional encrypted secret files contain protected content. The recipients file contains public keys.

Commit those repository resources only after checking that ordinary files and manifests contain no plaintext credentials.

## What stays on a machine?

| Shared through Git | Local to one machine |
| --- | --- |
| Manifest and profile defaults | Registration and saved profile choices |
| Tool declarations | Homebrew program, Node runtime and npm install location |
| Script sources, declarations and tracked inputs | Attempts and evidence of successful script runs |
| Ordinary source files | Home links and deployed regular files |
| Template sources and non-secret manifest inputs | Machine-local template inputs |
| Encrypted secret files and public recipients | Private age identity, decrypted targets |
| Git history | Dort history, recovery journals and local backups |

Dort's local settings and history live beneath the user's XDG configuration and state folders. See [Safety and troubleshooting](safety.md#where-state-lives). A backup can contain private information even when it is stored outside Git.

## Register a repository

Creating a repository initializes a Dort setup in a new folder. Attaching registers an existing Git tree containing a valid manifest. Cloning creates a new checkout and attempts registration. All three choose the local repository on which you work; they leave existing home files and packages alone.

Use the repository selector to change scope. A command can also select a registered repository with `--repo PATH`. Keep the source folder in place while live links point into it.

## Declare versus deploy

A declaration says what you want. A check observes reality. A reviewed deployment changes reality.

Saving a tool declaration, adding an existing repository file mapping, or choosing profiles does not install or deploy it. Adopting a home file is different: its review covers copying, mapping and linking in one step.

The [file modes](file-modes.md) explain how each resource reaches the home directory. The [environment guide](environment.md) combines ordinary links, tools and separately reviewed on-change scripts for a new setup.

## Move or stop using a repository

On Overview, **More** offers setting a startup repository, reconnecting a moved repository and forgetting a registration.

Forgetting removes local registration after reviewed pins are switched to live. It keeps existing source files, home links, history and backups. Do not delete the checkout while home links still point into it.

If you want regular local files and no links into the old repository, use the separately reviewed Unmanage workflows. See [Manage dotfiles](manage-dotfiles.md#move-links-between-repositories).

When a checkout moves, use the reconnect workflow and check the links afterward. Do not simply move the repository and assume existing absolute symlink targets follow it.

## Related guides

[Manifest schema](manifest.md) · [File modes](file-modes.md) · [Sync](sync.md)

# Upgrade and migrate Dort

Dort is still pre-1.0. Read the release notes before upgrading, especially if your repository contains pins or pending recovery operations.

## Before updating

1. Inspect Recovery and finish or safely resolve outstanding operations.
2. Back up your Git repository and verify that important changes are committed.
3. Keep a private backup of Dort's local configuration and state, including any age identity you need to decrypt existing secrets.
4. Review release-specific notes for any required state or manifest migration.

Install the desired version using your chosen [installation method](installation.md). Verify it with `dort --version`.

## State format changes

The v0.8.0 documentation warns that current state uses a new SQLite format and older databases are not migrated automatically. If moving from a version using the previous state format, finish Recovery and switch pinned links back to live on the old installation before moving the old state directory aside.

Keep the old state as a private backup. Start with a new state directory and register the correct repositories again; do not discard the previous directory until the setup and any needed recovery copies have been accounted for. Use only compatible upgraded binaries with the new state.

See [where state lives](safety.md#where-state-lives) and the release notes for the version you are leaving. Avoid moving state while pinned links depend on retained copies.

## Upgrade from v0.1.0

The following changes apply to legacy v0.1.0 manifests. Keep `schema = 1`.

- Change the platform key `ubuntu` to `linux` under `profiles.platform` and `files.overrides`. Existing profile names and paths can remain.
- Replace competing platform-specific install entries in each tool declaration with one supported install rule. Current providers are Homebrew and npm.
- For old APT or mise rules, choose a suitable supported provider or manage that tool separately. Update any `requires` references if removing a declaration.

Back up the manifest, then validate before applying:

```sh
dort manifest check --manifest "$HOME/dotfiles/dort.toml"
```

If a clone cannot register its old manifest, see [Repair an unregistered clone](manifest.md#repair-an-unregistered-clone). A repair changes the manifest only; it cannot decide between competing providers for you.

## Migrate npm and script settings

An older npm declaration may have a `runtime_tool` field. Dort ignores it and removes it when you edit the declaration. If ordering is important, add an explicit required tool. Configure one runtime and install location per repository in **Tools → 4 Settings**. Older per-tool settings are replaced when you explicitly save the shared provider choice.

Keep your existing compatible state directory when updating script support. Script attempts and successful on-change evidence are indexed in the local state database. Older private attempt records are imported once. If you used an older Dort binary that wrote records without updating this index, run `dort scripts rebuild-history`. It rebuilds the index from saved records without executing scripts.

## After updating

Validate the repository, check Managed and Declared and review the environment plan. Reconfirm any local choices that need rebuilding. An upgrade is not a request to upgrade packages or deploy new configuration files.

[Release notes](https://github.com/katesongsy/dort/releases) · [Safety and troubleshooting](safety.md)

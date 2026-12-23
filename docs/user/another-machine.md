# Use your setup on another machine

You have a Dort repository containing the configuration, tool declarations and scripts you want. This guide restores the selected parts of that setup on another computer while keeping control over what gets changed.

Before leaving your original machine, commit and push `dort.toml` and the source files it references using Git. Keep plaintext secrets and private keys out of Git; see [Secrets](secrets.md) for private material.

## Open the repository

[Install Dort](installation.md) on the new computer, ensure Git is on PATH, and launch `dort`.

- **Clone repository**. Press `Tab` to edit the fields. Enter a credential-free HTTPS URL, an SSH source, or an absolute local Git source in **Git source**. SSH uses system OpenSSH, your SSH agent and `~/.ssh/known_hosts`; load your key with `ssh-add` before cloning. Use an unused path for **New folder** and make sure its parent exists. Choose **Review clone and registration**. Check the source and destination, then approve **Clone and register**. Choose **Done** after a successful clone.
- **Create or attach**. If you already cloned the repository, press `Tab` to enter its folder in **Path**. The checkout must contain a valid `dort.toml`. Choose **Review read-only preview**, then approve **Confirm changes**. Choose **Done** after a successful attach. For a private HTTPS remote that needs a token or password, clone with Git outside Dort and use this path to attach the checkout.

| Situation | Action |
| --- | --- |
| A trusted HTTPS URL without embedded credentials, an SSH source, or a local Git source | **Clone repository** |
| You have already cloned the repository | **Create or attach**, pointing to the existing checkout |
| A private HTTPS repository that needs a token or password | Clone with Git outside Dort, then attach the checkout |

For Dort's clone workflow, use an unused destination folder with an existing parent. Review its source and destination before confirming. The cloned repository must have a valid `dort.toml` to register. SSH clone uses system OpenSSH, your SSH agent and `~/.ssh/known_hosts`. Load your key with `ssh-add` before cloning. For example, `dort --dry-run clone git@example.com:owner/dotfiles.git /path/to/new-repository` previews an SSH clone.

Cloning or attaching does not deploy files, install packages, execute scripts or change profile choices. If the clone remains unregistered because its manifest is invalid, [repair the manifest](manifest.md#repair-an-unregistered-clone) before continuing.

## Select the setup for this machine

In **Overview → Profiles**, set **Local choice** for profiles you want here. The base profile remains active. Review the selection and save it; choosing a profile changes local intent only.

For a work machine, you might enable a work profile and leave personal extras off. See [Profiles](profiles-and-tools.md) for how defaults and local choices interact.

## Review and apply

If your setup declares npm packages, choose a Node installation and npm install location in **Tools → 4 Settings**. If Node is not installed yet, install the declared prerequisite from Tools or use your preferred installation method, then select the runtime. Homebrew settings also live here. These choices are local to this registered repository on this host.

1. Open **Overview → Environment**. The review shows selected tools, files and pending on-change scripts.
2. If tools need checking, choose **Check environment**. Inspect and approve the package-manager queries.
3. Read the updated plan. Check required tool versions and every destination that will change. If Dort blocks a change because a local file already exists, inspect and preserve that file before deciding how to reconcile it.
4. Approve **Run environment** only when the proposed changes match what you want.

Dort installs missing supported packages and applies eligible ordinary links in dependency order. Pending on-change scripts require a fresh review after tools and files are verified. In the TUI, choose Resume for each next script review. Skip or decline a script if you want to inspect it first. If the run stops, steps already completed may remain in place. Use [environment recovery](environment.md#resume-a-stopped-run) rather than retrying blindly.

## Deploy other file modes

If your repository includes more than ordinary links:

- [Generated files](commands-generated.md): preview and deploy the rendered output for this machine.
- [Secrets](secrets.md): give this machine access to encrypted copies and deploy them separately.
- [Pinned links](sync.md): explicitly select and approve a pinned version after applying a live link.

The environment run does not deploy templates or secrets or activate incoming pinned revisions.

## Verify the setup

Refresh **Files → Managed** and inspect the expected links. Check the tools from **Tools → Declared** to confirm their current package-manager status. Open the generated and secret views for the items you deployed separately. Inspect completed attempts in [Scripts → History](scripts.md#history-and-recovery). Open Environment again to review any pending setup steps.

If you prefer the CLI, after cloning or attaching:

```sh
dort --repo "$HOME/dotfiles" profiles list
dort --repo "$HOME/dotfiles" environment check
dort --repo "$HOME/dotfiles" environment apply
dort --repo "$HOME/dotfiles" files list
```

Use the actual registered repository path. Review each command before confirming its effects.

You're ready to work on this machine. [Learn how to keep your machines in sync](sync.md).

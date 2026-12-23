# Use your setup on another machine

Start with a trusted Git repository configured for Dort. On the original machine, use Git outside Dort to stage, commit, and push `dort.toml` and the repository files it refers to. Keep plaintext credentials and private keys out of Git. To share secrets, follow [Secrets](secrets.md#set-up-keys).

## Open the repository

[Install Dort](getting-started.md) and make sure a trusted Git executable is on PATH. Run `dort` in a terminal. In **Overview**, choose one path:

- **Clone repository**. Press `Tab` to edit the fields. Enter a credential-free HTTPS URL, an SSH source, or an absolute local Git source in **Git source**. SSH uses system OpenSSH, your SSH agent and `~/.ssh/known_hosts`; load your key with `ssh-add` before cloning. Use an unused path for **New folder** and make sure its parent exists. Choose **Review clone and registration**. Check the source and destination, then approve **Clone and register**. Choose **Done** after a successful clone.
- **Create or attach**. If you already cloned the repository, press `Tab` to enter its folder in **Path**. The checkout must contain a valid `dort.toml`. Choose **Review read-only preview**, then approve **Confirm changes**. Choose **Done** after a successful attach. For a private HTTPS remote that needs a token or password, clone with Git outside Dort and use this path to attach the checkout.

Cloning or attaching chooses a repository without installing packages or changing your home files. If Dort keeps a clone but cannot register it, see [Repair an unregistered clone](manifest.md#repair-an-unregistered-clone).

## Choose what to use here

1. In **Overview**, open **Profiles**. Use **Local choice** to select the groups you want on this machine. `base` stays on. See [Choose profiles and check tools](profiles-and-tools.md#choose-profiles-on-this-machine).
2. Open **Overview → Environment**. Read the plan for the selected tools and home files. If the plan needs fresh tool results, choose **Check environment**. Read the package-manager commands, then approve **Run checks**. Results last for this session. Checking leaves tools and files unchanged. A setup without tools can skip this check.
3. Read the updated plan or fix any blockers it names. If the plan shows changes, check the paths and packages, then approve **Run environment**. Read the result, then press `Esc` to go back. Installs and link changes completed before a failure can stay in place. See [Safety and troubleshooting](safety.md) if the run stops.
4. Open **Files**, then **Managed**. Press `F5` to refresh the managed list and read the current links. Check that each intended link says **Linked**. Open its details if the status differs.

## Bring over other parts of your setup

- [Pin a live link](sync.md#pin-a-live-link) if you want it to stay at an approved commit. Pinning and later activation through **Git → Check incoming** require their own reviews.
- [Deploy generated files](commands-generated.md#generated-files) from **Files → Generated**. Review the output for this machine before deploying.
- [Deploy secrets](secrets.md#edit-or-deploy-an-encrypted-copy) separately from **Files → Secrets**. This machine needs a key that can read the saved copy.

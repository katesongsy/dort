# Quick start: your first environment

In this tutorial, you will save a configuration file and declare a tool in a local Git repository. You will then publish that repository so you can reuse the setup on a different machine.

You need [Dort and Git](installation.md). For the package step, you also need a working Homebrew installation. You can skip that step and finish the tutorial using files only.

## 1. Create a repository

Run `dort`. On **Overview**, choose **Create or attach** and enter an unused folder, such as `~/dotfiles`. Review the path and confirm creation.

You now have a Git repository containing `dort.toml`. Registering it has left your home files and packages unchanged.

## 2. Choose a file to manage

Use a regular, non-sensitive configuration file you already own, such as `~/.tmux.conf`. Read it privately and save a separate backup before adopting it. Avoid credentials, private tokens, symlinks and directories.

If you just want to try Dort, create a disposable demo file instead. These commands deliberately refuse to overwrite an existing file:

```sh
( set -C; printf 'theme = dark\n' > "$HOME/.dort-demo.conf" )
```

Use the demo file throughout this tutorial, substituting `.dort-demo.conf` for `.tmux.conf`.

## 3. Adopt the file

Open **Files → Discover**, select your file and choose **Adopt**. If it is absent from discovery, choose **Manual adopt** from **More** (`F2`).

Review the draft. It should describe the following mapping for the tmux example:

| Field | Example |
| --- | --- |
| ID | `tmux-conf` |
| Repository source | `files/.tmux.conf` |
| Home destination | `~/.tmux.conf` |
| Profiles | Base (leave blank) |

Open the preview. Check the file that will be saved in your repository and the link that will replace the original home file. When you have reviewed all effects, confirm the adoption. If the footer asks you to read to the end, scroll to the bottom first.

Return to **Files → Managed**. The status should be **Linked**. For tmux, the layout is now:

```text
~/dotfiles/
├── dort.toml
└── files/
    └── .tmux.conf
         ▲
         │
~/.tmux.conf (symbolic link)
```

Your application uses the same path as before. The file contents should match your backup. Adoption already creates the link; there is no second Apply step.

To verify from a shell:

```sh
ls -l "$HOME/.tmux.conf"
```

If you used the demo, inspect its link instead.

## 4. Declare a tool (optional)

Open **Tools → Declared** and choose **Add declaration**. Enter the following:

| Field | Value |
| --- | --- |
| ID | `rg` |
| Provider | Homebrew (`brew`) |
| Package | `ripgrep` |
| Version | Default/latest |
| Profiles | Base |

Review and save the declaration. This records that your environment should contain ripgrep; the package itself has not been installed.

If Dort cannot find the intended Homebrew program, choose it under **Tools → 4 Settings**. Choose **Check installed** and approve the displayed package-manager query. Dort now reports whether the package is installed. If ripgrep is already available through the selected provider, there is no missing package to install.

Package-manager commands can read configuration or change caches. See [Tool management](tools.md) for details.

## 5. Review the environment

In **Overview → Environment**, choose **Check environment** if the plan needs tool results. Review and approve the checks, then inspect the updated plan.

If tools are missing or active links need to be created, Dort lists the proposed changes. Resolve any blockers before approving **Run environment**. A file-only setup that is already linked may have nothing to do.

Package installation can leave partial changes on failure, and Dort cannot roll back packages. See [Reproduce your environment](environment.md).

## 6. Commit your setup

Quit Dort or open another terminal. In the repository, stage just the intended file and manifest:

```sh
cd "$HOME/dotfiles"
git add -- dort.toml files/.tmux.conf
git diff --cached
```

For the demo, stage `files/.dort-demo.conf` instead. Inspect the diff for sensitive information. When you are satisfied:

```sh
git commit -m "Save my development environment"
```

If Git asks for your identity, configure it for this repository with your name and email, then retry. You can also stage and commit through Lazygit if Dort detects it on PATH.

## 7. Publish the repository

Create an empty repository on your Git hosting service; a private repository is a sensible starting point. Do not add a README or other initial commit if you want to push your existing local history directly.

Use the remote URL supplied by the service. For example, substitute your actual URL for the placeholder:

```sh
git remote add origin YOUR_REPOSITORY_URL
git push -u origin HEAD
```

If an existing `origin` is already configured, inspect it with `git remote -v` and use it instead of adding another remote. Authenticate with your normal Git credentials outside Dort.

You now have a repository containing your file mapping and, if selected, ripgrep declaration. Git can carry that setup to a new machine.

## CLI walkthrough

If you prefer a shell-only setup, the same initial file workflow can be performed with these commands. Here the example assumes an unused repository folder and an existing regular tmux file that you reviewed and backed up.

```sh
dort init "$HOME/dotfiles"
dort --repo "$HOME/dotfiles" files plan adopt --id tmux-conf --source files/.tmux.conf "$HOME/.tmux.conf"
dort --repo "$HOME/dotfiles" files add --id tmux-conf --source files/.tmux.conf "$HOME/.tmux.conf"
dort --repo "$HOME/dotfiles" files list
```

Each mutating invocation asks you to review its own effects. Use the demo path if needed. A Homebrew user can then declare ripgrep:

```sh
dort --repo "$HOME/dotfiles" tools declare --declaration '{"id":"rg","install":{"provider":"brew","package":"ripgrep"}}'
dort --repo "$HOME/dotfiles" environment check
dort --repo "$HOME/dotfiles" environment apply
```

Finish by committing and pushing as above. Example paths and declarations are specific to this tutorial; check the reviews before proceeding.

## Finish

To keep the adopted file as a normal local file again, choose **Unmanage** in Files → Managed. The review explains which mapping and repository source will be removed. For the disposable demo, unmanage it, then remove the demo regular file if you no longer need it.

When you are ready, [use your setup on another machine](another-machine.md).

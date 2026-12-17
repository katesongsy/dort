# Manage your first file

Bring your existing `~/.tmux.conf` into a Git repository so you can commit your tmux settings and reuse them on another machine. If you don't use tmux, substitute your `~/.vimrc` or another config file you own and use. Choose a regular file, not a symlink.

Read the file privately before adopting it. Don't adopt files that contain credentials or other private settings. Keep a backup copy outside the repository. See [Sensitive content](safety.md#sensitive-content) for how to handle credentials.

## Create the repository

[Install and open Dort](getting-started.md#installation). If you already have a Dort repository open, use that repository and skip this section.

1. In **Overview**, choose **Create or attach** (`n`).
2. Press `Tab` to edit **Path**. Enter a path to an unused folder, such as `~/dotfiles`.
3. Choose **Review read-only preview**. Check the repository path. If the footer says **End Read**, press `End` to reach the last effect. Approve **Confirm changes**, then choose **Done** when Dort reports the repository is ready.

## Adopt your file

1. Open **Files** (`f`), then **Discover** (`2`). Select `.tmux.conf` if it says **Eligible**, then choose **Adopt** (`a`). If your file isn't listed, choose **Manual adopt** in **F2 More**.
2. Press `Tab` to edit **TARGET**. Use `Ctrl-U` to clear any existing path, then enter `~/.tmux.conf`. The `~/` prefix uses your home folder on each machine. Check that **ID** is `tmux-conf` and **SOURCE** is `files/.tmux.conf`. Fill them in if you chose **Manual adopt**. Leave **Profiles** blank to use `base`.
3. Choose **Review read-only preview**. Check that Dort will copy the file to `files/.tmux.conf` in the repository and replace `~/.tmux.conf` with a link to that copy. Choose **Full effects** (`F3`) if offered. Press `End` if the footer says **End Read**.
4. When **Adopt all** appears, press `y` once. This review covers one file. Dort copies and links the file in the same operation. No separate **Apply** is needed.
5. Open **Managed** (`1`) and check that the file says **Linked**. Open `~/.tmux.conf` and compare its contents with your backup. tmux still reads `~/.tmux.conf`. Edit the repository copy when you want to change the settings.

To back out, select the file in **Managed** and choose **Unmanage** (`u`). Check the file and its home path in the review, then approve **Confirm changes**. Dort restores a regular local file, removes the mapping, and deletes the repository source unless another mapping uses it.

## Commit your settings

Quit Dort with `q`. In your shell, change to the repository folder you chose in Dort. For tmux, stage the manifest and the adopted file:

```sh
git add -- dort.toml files/.tmux.conf
git diff --cached
```

If the staged diff contains only the intended changes and no sensitive content, run `git commit -m "Track tmux settings"`. If Git asks for your identity, set `git config --local user.name "Your Name"` and `git config --local user.email "you@example.com"` with your details, then retry.

When you're ready to share your settings, follow [Use your setup on another machine](another-machine.md).

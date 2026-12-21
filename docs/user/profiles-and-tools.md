# Choose profiles and check tools

A profile selects a group of files and tools for Dort to consider. Check **Managed** for live links and **Declared** for tool status. `base` is always on. Turning off another profile leaves its existing links and installed packages in place.

## Choose profiles on this machine

1. In **Overview**, open **Profiles**. Select a profile to see whether it's active and why.
2. Choose **Local choice**. Pick **On**, **Off**, or **Use defaults** to follow the repository and platform defaults.
3. Review the choice and approve **Save profile choice**. The choice applies to this repository on this machine. It leaves `dort.toml` unchanged. Choose **Done**, then return to **Overview** when finished.

To share a profile or change its defaults in the repository, use **New profile** or **Edit profile defaults**. Dort saves validated changes after review. See the [manifest reference](manifest.md#profiles) for the rules.

## Check or install tools

1. Open **Tools**, then **Declared**. This list shows what the repository asks for. To add a tool to the list without installing it, choose **Add declaration** in **F2 More**.
2. Choose **Check installed**. Read the package-manager commands and paths before approving **Run checks**. A check may read configuration or change caches. See [package-manager risks](safety.md#tool-checks-and-installs) before approving.
3. Read the results. **Installed** means the package manager reports the package. Open its details to see the package and version.
4. If a tool is missing and you want to install it, choose **Install missing**. Read the proposed packages and commands. Installers can run package code and change shared files. Approve only if you want to install every package in the review. Dort stops on the first failure and leaves earlier changes in place.

Check again before another install. For an uncertain result, see [Safety and troubleshooting](safety.md#recovery-and-blocked-writes). For inventory, settings, and command syntax, see [Tool commands](commands-tools.md).

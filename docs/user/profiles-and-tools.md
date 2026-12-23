# Choose profiles and check tools

Profiles select parts of your repository for one computer. Start here when you want a different combination of files, tools and scripts for work, personal projects or a different platform.

For the provider-specific setup and package installation guide, see [Declare and install tools](tools.md).

## Choose profiles on this machine

1. Open **Overview → Profiles** and select the profile.
2. Inspect whether it is active and why.
3. Choose **Local choice**, select On, Off or Use defaults, then review and confirm.
4. Return to Overview and open Environment to see the new selection.

The base profile is always active. Local choices stay on this computer and leave the manifest untouched. Disabling a profile does not uninstall its packages or unlink files already deployed.

## Create or change a shared profile

In the Profiles view, choose **New profile**, or edit an existing profile's defaults. Enter a name and choose the defaults:

- All hosts: selected by default on every supported host.
- macOS or Linux: selected by default on that platform.
- None: optional until selected locally or for a command.

Review the manifest change before saving. Use the same view to rename or delete unused profiles. You can edit file, tool and script declarations to assign them to a profile.

See [Profiles and tools](concepts-profiles.md) for selection rules and [manifest examples](manifest.md#profiles).

## Check selected profiles from the CLI

```sh
dort profiles list
dort profiles set work on
dort profiles set work off
dort profiles set work defaults
dort profiles list --profile work
```

Use a declared name in place of work. Review the saved choice when prompted. The flag `--profile work` adds the selection for a particular command without saving a local choice.

## Check and install tools

In **Tools → Declared**, choose **Check installed** to inspect package-manager status for the active selection. Then review **Install missing** if you want to install eligible packages, or use [Environment](environment.md) to review tools, dependent files and pending on-change scripts together.

Continue with [tool management](tools.md) for the command syntax, npm runtime setup and troubleshooting.

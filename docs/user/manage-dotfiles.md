# Manage dotfiles

Use ordinary file mappings for configuration files you want to keep in your repository and use through symbolic links in your home directory.

A mapping has an ID, a repository source, a home destination, optional profiles and tool prerequisites. The source `files/editorrc` might map to `~/.editorrc`. When Linked, the home filename points to the source.

## Choose the operation

| Action | Use it when | Immediate effect |
| --- | --- | --- |
| Adopt | Your regular file is in HOME | Copies it into Git checkout, saves mapping and creates link |
| Add file mapping | Source already exists in the repository | Saves the mapping; home path untouched |
| Apply | Mapping exists and link needs deploying | Reviews and writes ordinary home links |
| Edit file mapping | You want different profiles or required tools | Saves the declaration; applying remains separate |

The [file modes guide](file-modes.md) explains when generated files, pins or secrets are more appropriate.

## Adopt an existing file

Read the file privately and keep a backup. Ordinary adoption supports regular files, not symlinks, hard-linked files, directories or special objects. Use [Secrets](secrets.md) for private data.

Open **Files → Discover**. Select the eligible file and choose **Adopt**, or use Manual adopt from More. Review the drafted target, source and ID, then open the preview. Confirm only after checking the intended source copy and replacement link.

The result should appear as **Linked** under Managed. Adoption requires no separate Apply step. See the [quick start](first-dotfile.md) for a complete example.

The Discover view also supports ignoring paths; an ignored path remains on disk and is excluded from discovery. Use Ignored paths to review unignoring it later.

## Add a file already in the repository

Suppose `files/editorrc` exists in your checkout and you want it available at `~/.editorrc`.

1. In **Files → Managed**, choose **Add file mapping** and enter the ID, source and destination. Select profiles if needed.
2. Review and save the manifest change.
3. Select the saved mapping and choose **Apply**. Read the proposed link and approve.
4. Verify the Linked status.

Apply in Managed covers the selected item or marked items; Apply in Overview reviews all active links. Clear marks before confirming if you intended a single file.

If your home destination already contains an unexpected file or link, Dort blocks the ordinary apply. Inspect it before deciding whether to keep it, move it aside or reconcile it. Do not delete a file just to clear a blocker.

## Edit and verify

Edit the repository source to change a live linked file. Applications that edit through the link can also affect the repository source immediately. To delay upstream changes until you approve them, use [pinning](sync.md).

To change profiles or prerequisites, edit the mapping and save the manifest. For a new source or destination, unmanage the live link first, move the local copy if needed, then adopt under the new mapping.

Refresh Managed after changes outside Dort. It shows whether observed links still match their declarations. If an application replaced a symlink with a regular file, inspect the mismatch before reconciling.

## Stop managing or delete a file

| Action | Home destination | Mapping and source |
| --- | --- | --- |
| Unmanage | Restores a regular local copy | Removes mapping and any now-unused source |
| Delete file | Removes the home destination | Removes mapping and any now-unused source |
| Forget repository | Leaves live links; switches pins back to live on review | Removes registration; keeps checkout and manifest |

**Unmanage** is the normal off-ramp when you want to keep using a configuration outside Dort. If its link is already missing, Unmanage can restore a regular copy from the source.

Choose **Delete file** only when you intend to remove the home file too. Dort keeps recovery information, but verify the review carefully. Sources used by another mapping, including an inactive one, are retained.

If an unexpected regular file replaced a link, Unmanage lets you review **Keep local copy** or **Use source copy**. For readable text use View diff. The comparison covers one changed section of UTF-8 files up to 64 KiB each; sensitive, unsafe or unavailable files show a reason instead. With marked items, your copy choice applies to all selected mappings.

Delete of an unexpected file/link requires explicit approval and backs up that entry. Move directories or special files aside yourself rather than deleting them through this workflow. If a source is missing, restore it before choosing Use source copy.

## Move links between repositories

When migrating from an older repository to a newer one, you can preserve the old checkout and choose how its home links are transferred.

**Unmanage repository:** select the old repository in Overview, open More, and review Unmanage repository. Dort converts its installed links, including inactive ones, to regular home copies. A pinned link restores the retained version actually in use. Review skipped entries and reasons. The checkout, manifest and registration remain.

**Take over while applying:** open the new repository's Managed list and Apply the chosen mappings. If older repository links block the action, inspect Needs attention and choose Review force take over and apply. Read the old and new destinations, content comparison where available, pins released and remaining file effects before confirming. Dort offers takeover within Apply, not as an unrelated action.

Both workflows retain local recovery information. See [history and recovery](recovery.md).

## CLI examples

```sh
dort --repo "$HOME/dotfiles" files list
dort --repo "$HOME/dotfiles" files plan apply
dort --repo "$HOME/dotfiles" files apply
dort --repo "$HOME/dotfiles" files plan unmanage editor --mode keep
dort --repo "$HOME/dotfiles" files remove editor --mode keep
```

Use the declared file ID. See [file command reference](commands.md#files) for exact remove, conflict and confirmation options.
